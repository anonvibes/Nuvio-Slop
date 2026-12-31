//! Port of core/sync: SyncClientIdentity, SyncPreferenceJson, ProfileSettingsGuard/Sync/Upload,
//! SyncManager, AppForegroundMonitor, ProviderCredential*, PendingProviderCredentials, MediaServerSync,
//! KidsTmdbSettingsPolicy, UnsentSettingsPolicy, RetiredCommentsStorage, SyncPlatform.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::task::JoinHandle;

use crate::core::log;
use crate::core::storage::profile_key;
use crate::core::time::{iso_to_millis, now_millis};
use crate::core::{Core, StateFlow};

use super::{AuthState, ThemeSettingsStorage};
use crate::library::LibrarySourceMode;
use crate::servers::{merge_synced_servers, server_key, to_sync_payload, RefusedServerTypes, ServerSyncSnapshot, SyncedServer};
use crate::tracking::{
    effective_library_source_mode, effective_watch_progress_source, TrackingRefreshIntent,
    WatchProgressSource,
};

pub const DESKTOP_SYNC_PLATFORM: &str = "desktop";
pub const MOBILE_SYNC_PLATFORM: &str = "mobile";
pub const HOME_CATALOG_SHARED_SYNC_PLATFORM: &str = "home_catalog_shared";

const CLIENT_ID_LENGTH: usize = 32;
const CLIENT_ID_PREFIX: &str = "nuvio-mobile-";
const ORIGIN_CLIENT_ID_PARAM: &str = "p_origin_client_id";
const CLIENT_ID_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";

pub struct SyncClientIdentity {
    core: Arc<Core>,
    cached: parking_lot::Mutex<Option<String>>,
}
impl SyncClientIdentity {
    pub fn new(core: Arc<Core>) -> Self { Self { core, cached: parking_lot::Mutex::new(None) } }
    pub fn current_client_id(&self) -> String {
        let mut cached = self.cached.lock();
        if let Some(id) = cached.as_ref() {
            return id.clone();
        }
        let store = self.core.storage.store("nuvio_sync_client_identity");
        let stored = store
            .get_string("client_instance_id")
            .map(|id| id.trim().to_string())
            .filter(|id| is_valid_sync_client_id(id));
        let id = stored.unwrap_or_else(|| {
            let generated = generate_client_id();
            store.put_string("client_instance_id", Some(&generated));
            generated
        });
        *cached = Some(id.clone());
        id
    }
}

fn generate_client_id() -> String {
    let mut id = String::from(CLIENT_ID_PREFIX);
    while id.len() < CLIENT_ID_PREFIX.len() + CLIENT_ID_LENGTH {
        for byte in uuid::Uuid::new_v4().into_bytes() {
            // 252 = 7 * 36, so every letter is equally likely. Bytes 6 and 8 carry fixed UUID bits and are rare rejects.
            if byte < 252 && id.len() < CLIENT_ID_PREFIX.len() + CLIENT_ID_LENGTH {
                id.push(CLIENT_ID_ALPHABET[usize::from(byte) % CLIENT_ID_ALPHABET.len()] as char);
            }
        }
    }
    id
}

fn is_valid_sync_client_id(id: &str) -> bool {
    (16..=96).contains(&id.chars().count()) && id.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// Kotlin `JsonObjectBuilder.putSyncOriginClientId()`.
pub fn put_sync_origin_client_id(app: &crate::app::App, obj: &mut Map<String, Value>) {
    obj.insert(ORIGIN_CLIENT_ID_PARAM.to_string(), Value::String(app.account.sync_client_identity.current_client_id()));
}

fn encode_sync(kind: &str, value: Value) -> Value {
    let mut map = Map::new();
    map.insert("type".to_string(), Value::String(kind.to_string()));
    map.insert("value".to_string(), value);
    Value::Object(map)
}
pub fn encode_sync_string(value: &str) -> Value { encode_sync("string", Value::from(value)) }
pub fn encode_sync_boolean(value: bool) -> Value { encode_sync("boolean", Value::from(value)) }
pub fn encode_sync_int(value: i32) -> Value { encode_sync("int", Value::from(value)) }
pub fn encode_sync_float(value: f32) -> Value {
    // Kotlin writes a Float with its own shortest text (0.1, not 0.10000000149011612).
    let number = value.to_string().parse::<f64>().unwrap_or(f64::from(value));
    encode_sync("float", Value::from(number))
}
pub fn encode_sync_string_set(values: &BTreeSet<String>) -> Value {
    encode_sync("string_set", Value::Array(values.iter().cloned().map(Value::String).collect()))
}

fn sync_value<'a>(obj: &'a Map<String, Value>, key: &str, kind: &str) -> Option<&'a Value> {
    let entry = obj.get(key)?.as_object()?;
    if entry.get("type").and_then(Value::as_str) != Some(kind) {
        return None;
    }
    entry.get("value")
}
/// kotlinx `contentOrNull`: any primitive's text, but not null.
fn content(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
pub fn decode_sync_string(obj: &Map<String, Value>, key: &str) -> Option<String> {
    sync_value(obj, key, "string").and_then(content)
}
pub fn decode_sync_boolean(obj: &Map<String, Value>, key: &str) -> Option<bool> {
    match content(sync_value(obj, key, "boolean")?)?.to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}
pub fn decode_sync_int(obj: &Map<String, Value>, key: &str) -> Option<i32> {
    content(sync_value(obj, key, "int")?)?.parse().ok()
}
pub fn decode_sync_float(obj: &Map<String, Value>, key: &str) -> Option<f32> {
    content(sync_value(obj, key, "float")?)?.parse().ok()
}
pub fn decode_sync_string_set(obj: &Map<String, Value>, key: &str) -> Option<BTreeSet<String>> {
    let items = sync_value(obj, key, "string_set")?.as_array()?;
    Some(items.iter().filter_map(content).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileSettingsToken { pub profile_id: i32, pub generation: u64 }

/// Kotlin ProfileSettingsGuard (built from `{ activeProfileId }`; here the caller passes the id).
/// The lock is reentrant, as in Kotlin; never hold it across `.await`.
pub struct ProfileSettingsGuard {
    generation: parking_lot::ReentrantMutex<std::cell::Cell<u64>>,
}
impl ProfileSettingsGuard {
    pub fn new() -> Self { Self { generation: parking_lot::ReentrantMutex::new(std::cell::Cell::new(0)) } }
    pub fn with_lock<T>(&self, block: impl FnOnce() -> T) -> T {
        let _lock = self.generation.lock();
        block()
    }
    /// Kotlin `switching`: makes every token captured before this call stale.
    pub fn switching<T>(&self, block: impl FnOnce() -> T) -> T {
        let lock = self.generation.lock();
        lock.set(lock.get() + 1);
        block()
    }
    /// The profile id is read under the lock, so a token never pairs one profile's id with the
    /// next one's settings.
    pub fn capture<T>(&self, profile_id: impl FnOnce() -> i32, read: impl FnOnce() -> T) -> (ProfileSettingsToken, T) {
        let lock = self.generation.lock();
        let token = ProfileSettingsToken { profile_id: profile_id(), generation: lock.get() };
        (token, read())
    }
    pub fn run_if_current<T>(&self, token: ProfileSettingsToken, profile_id: impl FnOnce() -> i32, block: impl FnOnce() -> T) -> Option<T> {
        let lock = self.generation.lock();
        if token != (ProfileSettingsToken { profile_id: profile_id(), generation: lock.get() }) {
            return None;
        }
        Some(block())
    }
    pub fn invalidate(&self) { self.switching(|| ()) }
}
impl Default for ProfileSettingsGuard { fn default() -> Self { Self::new() } }

const PUSH_DEBOUNCE_MS: u64 = 500;
const PRIMARY_PROFILE_ID: i32 = 1;
const PLAYER_FEATURE: &str = "player_settings";
const DEBRID_FEATURE: &str = "debrid_settings";
const TMDB_FEATURE: &str = "tmdb_settings";
const MDBLIST_FEATURE: &str = "mdblist_settings";
const RETIRED_COMMENTS_STORE: &str = "nuvio_trakt_comments";
const RETIRED_COMMENTS_KEY: &str = "trakt_comments_enabled";

fn profile_credential_keys(feature: &str) -> &'static [&'static str] {
    match feature {
        PLAYER_FEATURE => &["animeskip_client_id", "introdb_api_key"],
        DEBRID_FEATURE => &["debrid_torbox_api_key", "debrid_premiumize_api_key", "debrid_real_debrid_api_key"],
        TMDB_FEATURE => &["tmdb_api_key"],
        MDBLIST_FEATURE => &["mdblist_api_key"],
        _ => &[],
    }
}

fn object(value: Option<&Value>) -> Map<String, Value> {
    value.and_then(Value::as_object).cloned().unwrap_or_default()
}

fn without_profile_credentials(feature: &str, mut payload: Map<String, Value>) -> Map<String, Value> {
    let keys = profile_credential_keys(feature);
    payload.retain(|key, _| !keys.contains(&key.as_str()));
    payload
}

fn preserving_local_profile_credentials(feature: &str, remote: Map<String, Value>, local: Map<String, Value>) -> Map<String, Value> {
    // Older versions may omit options introduced by a newer client. Absence must not reset a saved
    // switch; explicit remote values still win. Credentials use their separate sync channel.
    let mut preferences = local.clone();
    preferences.extend(without_profile_credentials(feature, remote));
    if feature == TMDB_FEATURE {
        return without_profile_credentials(feature, preferences);
    }
    for key in profile_credential_keys(feature) {
        match local.get(*key) {
            Some(value) => {
                preferences.insert(key.to_string(), value.clone());
            }
            None => {
                preferences.remove(*key);
            }
        }
    }
    preferences
}

const TEXT_FEATURES: [&str; 8] = [
    "poster_card_style_settings_payload", "custom_poster_url_pattern", "custom_poster_enabled_screens",
    "card_depth_style_settings_payload", "meta_screen_settings_payload", "collection_mobile_settings_payload",
    "continue_watching_settings_payload", "trakt_settings_payload",
];

/// The settings record in Kotlin's key order, with every default filled in (Kotlin
/// `MobileProfileSettingsBlob` decode followed by encode). None when it cannot be read.
fn normalize_blob(value: &Value) -> Option<Value> {
    let root = value.as_object()?;
    let version = match root.get("version") {
        None => 4,
        Some(v) => v.as_i64()?,
    };
    let features = match root.get("features") {
        None => Map::new(),
        Some(v) => v.as_object()?.clone(),
    };
    let text = |key: &str| match features.get(key) {
        None => Some(Value::from("")),
        Some(Value::String(s)) => Some(Value::from(s.as_str())),
        Some(_) => None,
    };
    let map = |key: &str| match features.get(key) {
        None => Some(Value::Object(Map::new())),
        Some(Value::Object(m)) => Some(Value::Object(m.clone())),
        Some(_) => None,
    };
    let flag = |group: &Map<String, Value>, key: &str, default: bool| match group.get(key) {
        None => Some(default),
        Some(v) => v.as_bool(),
    };
    let p2p = match features.get("p2p_settings") {
        None | Some(Value::Null) => Value::Null,
        Some(v) => {
            let group = v.as_object()?;
            json!({
                "p2p_enabled": flag(group, "p2p_enabled", false)?,
                "enable_upload": flag(group, "enable_upload", true)?,
                "hide_torrent_stats": flag(group, "hide_torrent_stats", true)?,
            })
        }
    };
    let notifications = match features.get("notifications_settings") {
        None => json!({ "episode_release_alerts_enabled": false }),
        Some(v) => json!({ "episode_release_alerts_enabled": flag(v.as_object()?, "episode_release_alerts_enabled", false)? }),
    };
    let mut out = Map::new();
    for key in [
        "theme_settings", "poster_card_style_settings_payload", "custom_poster_url_pattern", "custom_poster_enabled_screens",
        "card_depth_style_settings_payload", "player_settings", "stream_badge_settings", "p2p_settings", "debrid_settings",
        "tmdb_settings", "mdblist_settings", "meta_screen_settings_payload", "collection_mobile_settings_payload",
        "continue_watching_settings_payload", "trakt_settings_payload", "trakt_comments_settings", "notifications_settings",
    ] {
        let value = match key {
            "p2p_settings" => p2p.clone(),
            "notifications_settings" => notifications.clone(),
            key if TEXT_FEATURES.contains(&key) => text(key)?,
            key => map(key)?,
        };
        out.insert(key.to_string(), value);
    }
    Some(json!({ "version": version, "features": out }))
}

/// UnsentSettingsPolicy.kt: the edit time held in a pending marker ("milliseconds:random").
fn pending_settings_edited_at(marker: Option<&str>) -> Option<i64> {
    marker?.split(':').next()?.parse().ok()
}

fn keep_unsent_settings(edited_at_ms: Option<i64>, cloud_updated_at: Option<&str>, cloud_changed_since_sync: bool) -> bool {
    if !cloud_changed_since_sync {
        return true;
    }
    let Some(cloud_at) = cloud_updated_at.and_then(iso_to_millis) else { return true };
    edited_at_ms.is_some_and(|edited| cloud_at <= edited)
}

fn reconcile_settings(synced: Option<&Value>, local: &Value, remote: &Value, local_wins: bool) -> Value {
    match synced {
        None => remote.clone(),
        Some(synced) => merge_settings(synced, local, remote, local_wins),
    }
}

fn merge_settings(base: &Value, local: &Value, remote: &Value, local_wins: bool) -> Value {
    merge_setting(Some(base), Some(local), Some(remote), local_wins).unwrap_or_else(|| local.clone())
}

/// None is a setting that the copy does not hold.
fn merge_setting(base: Option<&Value>, local: Option<&Value>, remote: Option<&Value>, local_wins: bool) -> Option<Value> {
    if local == remote || remote == base {
        return local.cloned();
    }
    if local == base {
        return remote.cloned();
    }
    if let (Some(Value::Object(l)), Some(Value::Object(r))) = (local, remote) {
        let b = base.and_then(Value::as_object);
        let keys = l.keys().chain(r.keys().filter(|k| !l.contains_key(k.as_str())));
        let merged: Map<String, Value> = keys
            .filter_map(|k| merge_setting(b.and_then(|b| b.get(k)), l.get(k), r.get(k), local_wins).map(|v| (k.clone(), v)))
            .collect();
        return Some(Value::Object(merged));
    }
    merge_json_text(base, local, remote, local_wins).or_else(|| if local_wins { local.cloned() } else { remote.cloned() })
}

/// Several settings are a whole group saved as JSON text; merge the settings inside it.
fn merge_json_text(base: Option<&Value>, local: Option<&Value>, remote: Option<&Value>, local_wins: bool) -> Option<Value> {
    let group = |value: Option<&Value>| -> Option<Value> {
        serde_json::from_str::<Value>(value?.as_str()?).ok().filter(Value::is_object)
    };
    let (base_group, local_group, remote_group) = (group(base)?, group(local)?, group(remote)?);
    let merged = merge_setting(Some(&base_group), Some(&local_group), Some(&remote_group), local_wins)?;
    if merged == local_group {
        local.cloned()
    } else if merged == remote_group {
        remote.cloned()
    } else {
        Some(Value::String(merged.to_string()))
    }
}

/// KidsTmdbSettingsPolicy.kt
fn tmdb_settings_from_profile_blob(blob: &Value) -> Map<String, Value> {
    without_profile_credentials(TMDB_FEATURE, object(blob.get("features").and_then(|f| f.get(TMDB_FEATURE))))
}

/// The local choice wins, then the synced one, then the kids setup default.
fn kids_tmdb_preference(local: Option<bool>, remote: &Map<String, Value>, key: &str, default: bool) -> bool {
    local.or_else(|| decode_sync_boolean(remote, key)).unwrap_or(default)
}

fn tmdb_settings_with_preferences(settings: Map<String, Value>, preferences: [(&str, bool); 4]) -> Map<String, Value> {
    let mut updated = without_profile_credentials(TMDB_FEATURE, settings);
    for (key, value) in preferences {
        updated.insert(key.to_string(), encode_sync_boolean(value));
    }
    updated
}

fn with_shared_tmdb_settings(blob: &Value, shared: &Map<String, Value>) -> Value {
    let sanitized = without_profile_credentials(TMDB_FEATURE, shared.clone());
    if sanitized.is_empty() {
        return blob.clone();
    }
    let mut root = object(Some(blob));
    let mut features = object(root.get("features"));
    let mut merged = without_profile_credentials(TMDB_FEATURE, object(features.get(TMDB_FEATURE)));
    merged.extend(sanitized);
    features.insert(TMDB_FEATURE.to_string(), Value::Object(merged));
    root.insert("features".to_string(), Value::Object(features));
    Value::Object(root)
}

/// The first row of a table answer, as Kotlin's `decodeList` reads it: anything that is not a list of rows is
/// a failed download. Reading it as "nothing saved" would upload this device's copy over the account's.
fn first_row(response: &Value) -> anyhow::Result<Option<&Map<String, Value>>> {
    let Value::Array(rows) = response else { anyhow::bail!("unreadable answer: not a list") };
    rows.first().map(|row| row.as_object().ok_or_else(|| anyhow::anyhow!("unreadable answer: not a row"))).transpose()
}

struct SettingsRow {
    settings_json: Option<Value>,
    updated_at: Option<String>,
}

struct SyncInFlight<'a>(&'a ProfileSettingsSync);
impl Drop for SyncInFlight<'_> {
    fn drop(&mut self) {
        self.0.is_applying_remote_blob.store(false, Ordering::SeqCst);
        self.0.is_server_sync_in_flight.store(false, Ordering::SeqCst);
    }
}

pub struct ProfileSettingsSync {
    core: Arc<Core>,
    sync_mutex: tokio::sync::Mutex<()>,
    is_applying_remote_blob: AtomicBool,
    is_server_sync_in_flight: AtomicBool,
    skip_next_push_signature: parking_lot::Mutex<Option<String>>,
    /// Stops a request that outlives a sign-out from writing its record into the wiped storage.
    account_epoch: AtomicU64,
    observe_jobs: parking_lot::Mutex<Vec<JoinHandle<()>>>,
    /// Whose settings the observer last looked at.
    seen_profile_id: AtomicI32,
}
impl ProfileSettingsSync {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            sync_mutex: tokio::sync::Mutex::new(()),
            is_applying_remote_blob: AtomicBool::new(false),
            is_server_sync_in_flight: AtomicBool::new(false),
            skip_next_push_signature: Default::default(),
            account_epoch: AtomicU64::new(0),
            observe_jobs: Default::default(),
            seen_profile_id: AtomicI32::new(PRIMARY_PROFILE_ID),
        }
    }

    fn active_profile_id(&self) -> i32 { self.core.app().account.profile_repository.active_profile_id() }

    fn is_observing(&self) -> bool { self.observe_jobs.lock().last().is_some_and(|job| !job.is_finished()) }

    /// Records when an edit was made, so it can be weighed against the cloud copy, including after restart.
    pub fn mark_integration_preferences_changed(&self) {
        let marker = format!("{}:{}", now_millis(), uuid::Uuid::new_v4().as_u128() as i64);
        self.core.app().metadata.tmdb_settings_storage.save_pending_preferences(self.active_profile_id(), Some(&marker));
    }

    pub fn start_observing(&self) {
        self.ensure_repositories_loaded();
        let app = self.core.app();
        app.account.provider_credential_sync.start_observing();
        app.account.media_server_sync.start_observing();
        self.start_recording_edits();
    }

    /// For a login that cannot be renewed yet: edits get a time now and are uploaded later.
    pub fn start_recording_edits(&self) {
        if self.is_observing() {
            return;
        }
        self.ensure_repositories_loaded();
        self.observe_local_changes_and_push();
    }

    pub fn clear_account_state(&self) {
        self.account_epoch.fetch_add(1, Ordering::SeqCst);
        for job in self.observe_jobs.lock().drain(..) {
            job.abort();
        }
        *self.skip_next_push_signature.lock() = None;
        let app = self.core.app();
        app.account.provider_credential_sync.clear_account_state();
        app.account.media_server_sync.clear_account_state();
    }

    pub fn on_profile_changed(&self) {
        if !self.is_observing() {
            return;
        }
        let signature = self.current_observed_state_signature();
        *self.skip_next_push_signature.lock() = Some(signature);
        self.seen_profile_id.store(self.active_profile_id(), Ordering::SeqCst);
        self.core.app().account.provider_credential_sync.on_profile_changed();
    }

    pub async fn pull(&self, profile_id: i32) -> bool { self.sync(profile_id, false).await }

    pub async fn push_current(&self) -> bool {
        let profile_id = self.active_profile_id();
        self.sync(profile_id, true).await
    }

    /// Brings this device and the cloud into line. An edited setting is uploaded this way too, so
    /// an upload never replaces the cloud copy without reading it first.
    async fn sync(&self, profile_id: i32, edited: bool) -> bool {
        self.ensure_repositories_loaded();
        let _guard = self.sync_mutex.lock().await;
        if self.active_profile_id() != profile_id {
            return false;
        }
        self.is_server_sync_in_flight.store(true, Ordering::SeqCst);
        // Cleared on the way out even if the task is cancelled mid-request.
        let in_flight = SyncInFlight(self);
        let result = self.sync_locked(profile_id, edited).await;
        drop(in_flight);
        result.unwrap_or_else(|error| {
            log::line("ProfileSettingsSync", &format!("pull(profileId={profile_id}) failed: {error}"));
            false
        })
    }

    async fn sync_locked(&self, profile_id: i32, edited: bool) -> anyhow::Result<bool> {
        let app = self.core.app();
        let guard = &app.account.profile_repository.settings_guard;
        let user_id = self.sync_user_id();
        let epoch = self.account_epoch.load(Ordering::SeqCst);
        let pending = app.metadata.tmdb_settings_storage.load_pending_preferences(profile_id);
        let synced = self.load_synced_signature(profile_id, user_id.as_deref());
        let (token, local) = guard.capture(|| self.active_profile_id(), || self.export_settings_blob());
        if token.profile_id != profile_id {
            return Ok(false);
        }
        // The settings as last synced differ from what is stored now: a change never reached the cloud.
        let unsent = pending.is_some() || synced.as_ref().is_some_and(|s| *s != local);

        let row = self.fetch_platform_settings_row(profile_id, DESKTOP_SYNC_PLATFORM).await?;
        let (remote_json, updated_at) = match row {
            Some(row) => (row.settings_json, row.updated_at),
            None => (None, None),
        };
        if self.active_profile_id() != profile_id {
            return Ok(false);
        }
        // A new platform may have no settings blob yet.
        if remote_json.is_none() && (unsent || edited) {
            return Ok(self.push_current_profile_to_remote_locked(profile_id).await);
        }
        self.is_applying_remote_blob.store(true, Ordering::SeqCst);
        // A record that cannot be read is never replaced.
        let remote = normalize_blob(remote_json.as_ref().unwrap_or(&local))
            .ok_or_else(|| anyhow::anyhow!("failed to decode remote settings blob"))?;
        if remote == local {
            guard.with_lock(|| {
                self.clear_pending_if_unchanged(profile_id, pending.as_deref());
                self.save_synced_signature(profile_id, user_id.as_deref(), epoch, &local);
            });
            return Ok(false);
        }
        let local_wins = keep_unsent_settings(
            pending_settings_edited_at(pending.as_deref()),
            updated_at.as_deref(),
            synced.as_ref() != Some(&remote),
        );
        let reconciled = reconcile_settings(synced.as_ref(), &local, &remote, local_wins);
        if self.active_profile_id() != profile_id {
            return Ok(false);
        }
        let mut applied = false;
        let mut upload = false;
        let current = guard.run_if_current(token, || self.active_profile_id(), || -> anyhow::Result<()> {
            let now = self.export_settings_blob();
            // What was changed here while the cloud copy was being fetched stays.
            let merged = merge_settings(&local, &now, &reconciled, true);
            if merged != now {
                let blob = normalize_blob(&merged).ok_or_else(|| anyhow::anyhow!("failed to decode merged settings"))?;
                self.apply_remote_blob(&blob);
                let signature = self.current_observed_state_signature();
                *self.skip_next_push_signature.lock() = Some(signature);
                applied = true;
            }
            if merged == remote {
                self.clear_pending_if_unchanged(profile_id, pending.as_deref());
                // What this device now holds, not what was sent: applying can keep local values.
                self.save_synced_signature(profile_id, user_id.as_deref(), epoch, &self.export_settings_blob());
            } else {
                // What the cloud holds, so a failed upload is still seen as unsent.
                self.save_synced_signature(profile_id, user_id.as_deref(), epoch, &remote);
                upload = true;
            }
            Ok(())
        });
        match current {
            None => return Ok(false),
            Some(result) => result?,
        }
        let uploaded = upload && self.push_current_profile_to_remote_locked(profile_id).await;
        Ok(applied || uploaded)
    }

    async fn push_current_profile_to_remote_locked(&self, expected_profile_id: i32) -> bool {
        let app = self.core.app();
        let guard = &app.account.profile_repository.settings_guard;
        let (token, (blob, pending)) = guard.capture(|| self.active_profile_id(), || {
            (
                self.export_settings_blob(),
                app.metadata.tmdb_settings_storage.load_pending_preferences(self.active_profile_id()),
            )
        });
        let profile_id = token.profile_id;
        if profile_id != expected_profile_id {
            return false;
        }
        // Blob and profile id were captured together, so a profile switch during the upload cannot
        // publish the next profile's preferences under this one.
        let user_id = self.sync_user_id();
        let epoch = self.account_epoch.load(Ordering::SeqCst);
        if let Err(error) = self.push_settings_blob(profile_id, &blob, DESKTOP_SYNC_PLATFORM).await {
            log::line("ProfileSettingsSync", &format!("push(profileId={profile_id}) failed: {error}"));
            return false;
        }
        guard.with_lock(|| {
            self.clear_pending_if_unchanged(profile_id, pending.as_deref());
            self.save_synced_signature(profile_id, user_id.as_deref(), epoch, &blob);
        });
        true
    }

    /// Seeds a newly-created profile with the settings of the currently active one.
    pub async fn seed_profile_from_current(&self, profile_id: i32) -> bool {
        self.seed_profile_from(self.active_profile_id(), profile_id).await
    }

    /// One-time copy of one profile's settings onto another, without selecting either.
    pub async fn seed_profile_from(&self, source_profile_id: i32, profile_id: i32) -> bool {
        self.ensure_repositories_loaded();
        let _guard = self.sync_mutex.lock().await;
        if source_profile_id == profile_id {
            return false;
        }
        match self.seed_locked(source_profile_id, profile_id).await {
            Ok(seeded) => seeded,
            Err(error) => {
                log::line("ProfileSettingsSync", &format!("seedProfileFrom({source_profile_id}, {profile_id}) failed: {error}"));
                false
            }
        }
    }

    async fn seed_locked(&self, source_profile_id: i32, profile_id: i32) -> anyhow::Result<bool> {
        let blob = if self.active_profile_id() == source_profile_id {
            let blob = self.export_settings_blob();
            Some(blob).filter(|_| self.active_profile_id() == source_profile_id)
        } else {
            let mut source = self.fetch_platform_settings_json(source_profile_id, DESKTOP_SYNC_PLATFORM).await?;
            if source.is_none() && source_profile_id != PRIMARY_PROFILE_ID {
                source = self.fetch_platform_settings_json(PRIMARY_PROFILE_ID, DESKTOP_SYNC_PLATFORM).await?;
            }
            source.as_ref().and_then(normalize_blob)
        };
        let Some(blob) = blob else { return Ok(false) };
        self.push_settings_blob(profile_id, &blob, DESKTOP_SYNC_PLATFORM).await?;
        Ok(true)
    }

    /// Save the kids setup defaults to both platform blobs, so desktop and mobile agree without
    /// copying either platform's unrelated settings.
    pub async fn sync_kids_tmdb_settings(&self, profile_id: i32) -> anyhow::Result<()> {
        let _guard = self.sync_mutex.lock().await;
        self.sync_kids_locked(profile_id).await.inspect_err(|error| {
            log::line("ProfileSettingsSync", &format!("Kids TMDB settings sync failed for profile {profile_id}: {error}"));
        })
    }

    async fn sync_kids_locked(&self, profile_id: i32) -> anyhow::Result<()> {
        let app = self.core.app();
        let kids = app
            .account
            .profile_repository
            .state
            .value()
            .profiles
            .iter()
            .find(|p| p.profile_index == profile_id)
            .is_some_and(|p| p.kids_enabled);
        if !kids {
            return Ok(());
        }
        let active = self.active_profile_id() == profile_id;
        let own_blob = if active {
            Some(self.export_settings_blob())
        } else {
            self.fetch_platform_settings_json(profile_id, DESKTOP_SYNC_PLATFORM).await?
        };
        let original = own_blob.clone().unwrap_or_else(|| Value::Object(Map::new()));
        let remote = tmdb_settings_from_profile_blob(&original);
        let storage = &app.metadata.tmdb_settings_storage;
        let choose = |local: Option<bool>, key: &str, default: bool| kids_tmdb_preference(local, &remote, key, default);
        let enabled = choose(storage.load_enabled_for_profile(profile_id), "tmdb_enabled", true);
        let use_credits = choose(storage.load_use_credits_for_profile(profile_id), "tmdb_use_credits", true);
        let use_productions = choose(storage.load_use_productions_for_profile(profile_id), "tmdb_use_productions", false);
        let use_networks = choose(storage.load_use_networks_for_profile(profile_id), "tmdb_use_networks", false);
        let preferences = [
            ("tmdb_enabled", enabled),
            ("tmdb_use_credits", use_credits),
            ("tmdb_use_productions", use_productions),
            ("tmdb_use_networks", use_networks),
        ];
        let shared = tmdb_settings_with_preferences(remote.clone(), preferences);
        // The Kotlin engine's "shared_tmdb_v1" bucket belongs to the parent fork's own server and is
        // switched off (OFFICIAL_NUVIO_SERVER), so nothing is written there.
        if let Some(own) = &own_blob {
            self.push_settings_blob(profile_id, &with_shared_tmdb_settings(own, &shared), DESKTOP_SYNC_PLATFORM).await?;
        }
        if let Some(other) = self.fetch_platform_settings_json(profile_id, MOBILE_SYNC_PLATFORM).await? {
            self.push_settings_blob(profile_id, &with_shared_tmdb_settings(&other, &shared), MOBILE_SYNC_PLATFORM).await?;
        }
        storage.save_kids_profile_settings(profile_id, None, Some(enabled), Some(use_credits), Some(use_productions), Some(use_networks));
        if active {
            app.metadata.tmdb_settings_repository.on_profile_changed();
        }
        // These four were set by the app and already uploaded, so they are not an unsent change.
        let user_id = self.sync_user_id();
        if let Some(record) = self.load_synced_signature(profile_id, user_id.as_deref()) {
            let tmdb = tmdb_settings_with_preferences(tmdb_settings_from_profile_blob(&record), preferences);
            let updated = with_shared_tmdb_settings(&record, &tmdb);
            self.save_synced_signature(profile_id, user_id.as_deref(), self.account_epoch.load(Ordering::SeqCst), &updated);
        }
        Ok(())
    }

    fn observe_local_changes_and_push(&self) {
        let app = self.core.app();
        let changed = Arc::new(tokio::sync::Notify::new());
        let mut jobs = self.observe_jobs.lock();
        for job in jobs.drain(..) {
            job.abort();
        }
        macro_rules! watch_flow {
            ($flow:expr) => {{
                let changed = changed.clone();
                jobs.push($flow.collect(move |_| {
                    changed.notify_one();
                    std::future::ready(())
                }));
            }};
        }
        let theme = &app.account.theme_settings_repository;
        watch_flow!(theme.selected_theme_preference);
        watch_flow!(theme.custom_theme_preference);
        watch_flow!(theme.amoled_enabled);
        watch_flow!(theme.liquid_glass_native_tab_bar_enabled);
        watch_flow!(theme.desktop_navigation_layout);
        watch_flow!(theme.nav_bar_glow_enabled);
        watch_flow!(theme.nav_bar_style);
        watch_flow!(app.social.poster_card_style_repository.ui_state);
        watch_flow!(app.home.custom_poster_url_repository.pattern);
        watch_flow!(app.home.custom_poster_url_repository.enabled_screens);
        watch_flow!(app.social.card_depth_style_repository.ui_state);
        watch_flow!(app.player_settings.player_settings_repository.ui_state);
        watch_flow!(app.streams.stream_badge_settings_repository.ui_state);
        watch_flow!(app.debrid.p2p_settings_repository.ui_state);
        watch_flow!(app.debrid.debrid_settings_repository.ui_state);
        watch_flow!(app.metadata.tmdb_settings_repository.ui_state);
        watch_flow!(app.metadata.mdb_list_settings_repository.ui_state);
        watch_flow!(app.content.meta_screen_settings_repository.ui_state);
        watch_flow!(app.home.collection_mobile_settings_repository.ui_state);
        watch_flow!(app.watch.continue_watching_preferences_repository.ui_state);
        watch_flow!(app.tracking.tracking_settings_repository.ui_state);
        watch_flow!(app.social.episode_release_notifications_repository.ui_state);

        self.seen_profile_id.store(self.active_profile_id(), Ordering::SeqCst);
        let mut seen_signature = self.current_observed_state_signature();
        let task_app = app.clone();
        // Kept last: `is_observing` looks at it.
        jobs.push(tokio::spawn(async move {
            let this = &task_app.account.profile_settings_sync;
            loop {
                changed.notified().await;
                // Repositories publish before writing to storage, so read the signature after the debounce.
                while tokio::time::timeout(Duration::from_millis(PUSH_DEBOUNCE_MS), changed.notified()).await.is_ok() {}
                let signature = this.current_observed_state_signature();
                let profile_id = this.active_profile_id();
                let skip = this.skip_next_push_signature.lock().take();
                // Not a user's change: a repeat, another profile's settings, or an applied cloud copy.
                let edited = signature != seen_signature
                    && skip.as_ref() != Some(&signature)
                    && profile_id == this.seen_profile_id.load(Ordering::SeqCst);
                seen_signature = signature;
                this.seen_profile_id.store(profile_id, Ordering::SeqCst);
                if !edited {
                    continue;
                }
                this.mark_if_unsent(profile_id);
                let signed_in = matches!(
                    task_app.account.auth_repository.state.value(),
                    AuthState::Authenticated { is_anonymous: false, session_pending: false, .. }
                );
                if !signed_in
                    || this.is_applying_remote_blob.load(Ordering::SeqCst)
                    || this.is_server_sync_in_flight.load(Ordering::SeqCst)
                {
                    continue;
                }
                this.sync(profile_id, true).await;
            }
        }));
    }

    fn mark_if_unsent(&self, profile_id: i32) {
        self.core.app().account.profile_repository.settings_guard.with_lock(|| {
            if self.active_profile_id() != profile_id {
                return;
            }
            // No record yet means these may be first-run defaults, which must never beat the cloud.
            let user_id = self.sync_user_id();
            let Some(synced) = self.load_synced_signature(profile_id, user_id.as_deref()) else { return };
            if self.export_settings_blob() != synced {
                self.mark_integration_preferences_changed();
            }
        });
    }

    fn sync_user_id(&self) -> Option<String> {
        match self.core.app().account.auth_repository.state.value() {
            AuthState::Authenticated { user_id, is_anonymous: false, .. } => Some(user_id),
            _ => None,
        }
    }

    fn load_synced_signature(&self, profile_id: i32, user_id: Option<&str>) -> Option<Value> {
        let user_id = user_id?;
        let stored = self.core.app().metadata.tmdb_settings_storage.load_synced_settings(profile_id)?;
        let (owner, record) = stored.split_once('\n')?;
        if owner != user_id {
            return None;
        }
        // Read back through the current shape, so a field added by an update is not seen as a change.
        normalize_blob(&serde_json::from_str(record).ok()?)
    }

    fn save_synced_signature(&self, profile_id: i32, user_id: Option<&str>, epoch: u64, signature: &Value) {
        let Some(user_id) = user_id else { return };
        if epoch != self.account_epoch.load(Ordering::SeqCst) {
            return;
        }
        let record = format!("{user_id}\n{signature}");
        self.core.app().metadata.tmdb_settings_storage.save_synced_settings(profile_id, Some(&record));
    }

    fn clear_pending_if_unchanged(&self, profile_id: i32, pending: Option<&str>) {
        let app = self.core.app();
        let storage = &app.metadata.tmdb_settings_storage;
        if pending.is_some() && storage.load_pending_preferences(profile_id).as_deref() == pending {
            storage.save_pending_preferences(profile_id, None);
        }
    }

    async fn fetch_platform_settings_json(&self, profile_id: i32, platform: &str) -> anyhow::Result<Option<Value>> {
        Ok(self.fetch_platform_settings_row(profile_id, platform).await?.and_then(|row| row.settings_json))
    }

    async fn fetch_platform_settings_row(&self, profile_id: i32, platform: &str) -> anyhow::Result<Option<SettingsRow>> {
        let response = self
            .core
            .supabase
            .rpc("sync_pull_profile_settings_blob", json!({ "p_profile_id": profile_id, "p_platform": platform }))
            .await?;
        let Some(row) = first_row(&response)? else { return Ok(None) };
        let settings_json = match row.get("settings_json") {
            None | Some(Value::Null) => None,
            Some(settings) if settings.is_object() => Some(settings.clone()),
            Some(_) => anyhow::bail!("unreadable profile settings answer"),
        };
        Ok(Some(SettingsRow {
            settings_json,
            updated_at: row.get("updated_at").and_then(Value::as_str).map(str::to_string),
        }))
    }

    async fn push_settings_blob(&self, profile_id: i32, blob: &Value, platform: &str) -> anyhow::Result<()> {
        let mut params = Map::new();
        params.insert("p_profile_id".to_string(), Value::from(profile_id));
        params.insert("p_platform".to_string(), Value::from(platform));
        params.insert("p_settings_json".to_string(), blob.clone());
        put_sync_origin_client_id(&self.core.app(), &mut params);
        self.core.supabase.rpc("sync_push_profile_settings_blob", Value::Object(params)).await?;
        Ok(())
    }

    fn export_settings_blob(&self) -> Value {
        let app = self.core.app();
        app.account.profile_repository.settings_guard.with_lock(|| {
            self.ensure_repositories_loaded();
            let text = |payload: Option<String>| payload.unwrap_or_default().trim().to_string();
            let profile_id = self.active_profile_id();
            let poster = self.core.storage.store("nuvio_poster_card_style").get_string(&profile_key("poster_card_style", profile_id));
            let depth = self.core.storage.store("nuvio_card_depth_style").get_string(&profile_key("card_depth_style_payload", profile_id));
            let watching = self
                .core
                .storage
                .store("nuvio_continue_watching_preferences")
                .get_string(&profile_key("continue_watching_preferences", profile_id));
            let poster_storage = &app.home.custom_poster_url_repository.storage;
            // Blank means never set, so every screen switched off needs a word of its own.
            let screens = poster_storage
                .load_enabled_screens()
                .map(|mut keys| {
                    keys.sort();
                    let joined = keys.join(",");
                    if joined.is_empty() { "none".to_string() } else { joined }
                })
                .unwrap_or_default();
            let p2p = app.debrid.p2p_settings_repository.ui_state.value();
            let mut retired = Map::new();
            if let Some(value) = self.core.storage.store(RETIRED_COMMENTS_STORE).get_boolean(&profile_key(RETIRED_COMMENTS_KEY, profile_id)) {
                retired.insert(RETIRED_COMMENTS_KEY.to_string(), encode_sync_boolean(value));
            }
            let player = without_profile_credentials(PLAYER_FEATURE, app.player_settings.player_settings_storage.export_to_sync_payload());
            let debrid = without_profile_credentials(DEBRID_FEATURE, app.debrid.debrid_settings_storage.export_to_sync_payload());
            let tmdb = without_profile_credentials(TMDB_FEATURE, object(Some(&app.metadata.tmdb_settings_storage.export_to_sync_payload())));
            let mdb_list =
                without_profile_credentials(MDBLIST_FEATURE, object(Some(&app.metadata.mdb_list_settings_storage.export_to_sync_payload())));
            let features = json!({
                "theme_settings": ThemeSettingsStorage::export_to_sync_payload(&self.core),
                "poster_card_style_settings_payload": text(poster),
                "custom_poster_url_pattern": text(poster_storage.load_pattern()),
                "custom_poster_enabled_screens": screens,
                "card_depth_style_settings_payload": text(depth),
                "player_settings": player,
                "stream_badge_settings": app.streams.stream_badge_settings_repository.export_to_sync_payload(),
                "p2p_settings": {
                    "p2p_enabled": p2p.p2p_enabled,
                    "enable_upload": p2p.enable_upload,
                    "hide_torrent_stats": p2p.hide_torrent_stats,
                },
                "debrid_settings": debrid,
                "tmdb_settings": tmdb,
                "mdblist_settings": mdb_list,
                "meta_screen_settings_payload": text(app.content.meta_screen_settings_storage.load_payload()),
                "collection_mobile_settings_payload": text(app.home.collection_mobile_settings_repository.storage.load_payload()),
                "continue_watching_settings_payload": text(watching),
                "trakt_settings_payload": text(crate::tracking::TrackingSettingsStorage::load_payload(&self.core)),
                "trakt_comments_settings": retired,
                "notifications_settings": {
                    "episode_release_alerts_enabled": app.social.episode_release_notifications_repository.ui_state.value().is_enabled,
                },
            });
            json!({ "version": 4, "features": features })
        })
    }

    /// `blob` has been through `normalize_blob`.
    fn apply_remote_blob(&self, blob: &Value) {
        let app = self.core.app();
        let features = object(blob.get("features"));
        let text = |key: &str| features.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let map = |key: &str| object(features.get(key));
        let profile_id = self.active_profile_id();

        ThemeSettingsStorage::replace_from_sync_payload(&self.core, &Value::Object(map("theme_settings")));
        app.account.theme_settings_repository.on_profile_changed();

        self.core.storage.store("nuvio_poster_card_style").put_string(
            &profile_key("poster_card_style", profile_id),
            Some(&text("poster_card_style_settings_payload")),
        );
        app.social.poster_card_style_repository.on_profile_changed();

        let poster_storage = &app.home.custom_poster_url_repository.storage;
        let pattern = text("custom_poster_url_pattern");
        poster_storage.save_pattern(Some(pattern.as_str()).filter(|p| !p.trim().is_empty()));
        let screens = text("custom_poster_enabled_screens");
        let screens: Option<Vec<String>> = (!screens.trim().is_empty()).then(|| screens.split(',').map(str::to_string).collect());
        poster_storage.save_enabled_screens(screens.as_deref());
        app.home.custom_poster_url_repository.on_profile_changed();
        app.home.home_repository.apply_current_settings();

        self.core.storage.store("nuvio_card_depth_style").put_string(
            &profile_key("card_depth_style_payload", profile_id),
            Some(&text("card_depth_style_settings_payload")),
        );
        app.social.card_depth_style_repository.on_profile_changed();

        let player_storage = &app.player_settings.player_settings_storage;
        let local_player = player_storage.export_to_sync_payload();
        let local_intro_db_key = player_storage.load_string("introdb_api_key");
        player_storage.replace_from_sync_payload(&preserving_local_profile_credentials(PLAYER_FEATURE, map("player_settings"), local_player));
        if let Some(key) = local_intro_db_key {
            player_storage.save_string("introdb_api_key", Some(&key));
        }
        app.player_settings.player_settings_repository.on_profile_changed();

        app.streams.stream_badge_settings_repository.replace_from_sync_payload(&map("stream_badge_settings"));
        app.streams.stream_badge_settings_repository.on_profile_changed();

        if let Some(p2p) = features.get("p2p_settings").and_then(Value::as_object) {
            let flag = |key: &str| p2p.get(key).and_then(Value::as_bool).unwrap_or_default();
            let repository = &app.debrid.p2p_settings_repository;
            repository.set_p2p_enabled(flag("p2p_enabled"));
            repository.set_enable_upload(flag("enable_upload"));
            repository.set_hide_torrent_stats(flag("hide_torrent_stats"));
        }

        let debrid_storage = &app.debrid.debrid_settings_storage;
        let local = debrid_storage.export_to_sync_payload();
        debrid_storage.replace_from_sync_payload(&preserving_local_profile_credentials(DEBRID_FEATURE, map("debrid_settings"), local));
        app.debrid.debrid_settings_repository.on_profile_changed();

        let tmdb_storage = &app.metadata.tmdb_settings_storage;
        let local = object(Some(&tmdb_storage.export_to_sync_payload()));
        tmdb_storage.replace_from_sync_payload(&Value::Object(preserving_local_profile_credentials(TMDB_FEATURE, map("tmdb_settings"), local)));
        app.metadata.tmdb_settings_repository.on_profile_changed();

        let mdb_storage = &app.metadata.mdb_list_settings_storage;
        let local = object(Some(&mdb_storage.export_to_sync_payload()));
        mdb_storage.replace_from_sync_payload(&Value::Object(preserving_local_profile_credentials(MDBLIST_FEATURE, map("mdblist_settings"), local)));
        app.metadata.mdb_list_metadata_service.clear_cache();
        app.metadata.mdb_list_settings_repository.on_profile_changed();

        app.content.meta_screen_settings_storage.save_payload(&text("meta_screen_settings_payload"));
        app.content.meta_screen_settings_repository.on_profile_changed();

        app.home.collection_mobile_settings_repository.storage.save_payload(&text("collection_mobile_settings_payload"));
        app.home.collection_mobile_settings_repository.on_profile_changed();

        self.core.storage.store("nuvio_continue_watching_preferences").put_string(
            &profile_key("continue_watching_preferences", profile_id),
            Some(&text("continue_watching_settings_payload")),
        );
        app.watch.continue_watching_preferences_repository.on_profile_changed();

        crate::tracking::TrackingSettingsStorage::save_payload(&self.core, &text("trakt_settings_payload"));
        app.tracking.tracking_settings_repository.on_profile_changed();

        let retired_store = self.core.storage.store(RETIRED_COMMENTS_STORE);
        let retired_key = profile_key(RETIRED_COMMENTS_KEY, profile_id);
        retired_store.remove(&retired_key);
        if let Some(value) = decode_sync_boolean(&map("trakt_comments_settings"), RETIRED_COMMENTS_KEY) {
            retired_store.put_boolean(&retired_key, value);
        }

        let alerts = features
            .get("notifications_settings")
            .and_then(|n| n.get("episode_release_alerts_enabled"))
            .and_then(Value::as_bool)
            .unwrap_or_default();
        app.social.episode_release_notifications_repository.apply_from_sync_enabled(alerts);
    }

    fn ensure_repositories_loaded(&self) {
        let app = self.core.app();
        app.account.theme_settings_repository.ensure_loaded();
        app.social.poster_card_style_repository.ensure_loaded();
        app.home.custom_poster_url_repository.ensure_loaded();
        app.social.card_depth_style_repository.ensure_loaded();
        app.player_settings.player_settings_repository.ensure_loaded();
        app.streams.stream_badge_settings_repository.ensure_loaded();
        app.debrid.p2p_settings_repository.ensure_loaded();
        app.debrid.debrid_settings_repository.ensure_loaded();
        app.metadata.tmdb_settings_repository.ensure_loaded();
        app.metadata.mdb_list_settings_repository.ensure_loaded();
        app.content.meta_screen_settings_repository.ensure_loaded();
        app.home.collection_mobile_settings_repository.ensure_loaded();
        app.watch.continue_watching_preferences_repository.ensure_loaded();
        app.tracking.tracking_settings_repository.ensure_loaded();
        app.social.episode_release_notifications_repository.ensure_loaded();
    }

    fn current_observed_state_signature(&self) -> String {
        let app = self.core.app();
        let theme = &app.account.theme_settings_repository;
        [
            format!("{:?}", theme.selected_theme_preference.value()),
            format!("{:?}", theme.custom_theme_preference.value()),
            format!("{:?}", theme.amoled_enabled.value()),
            format!("{:?}", theme.liquid_glass_native_tab_bar_enabled.value()),
            format!("{:?}", theme.desktop_navigation_layout.value()),
            format!("{:?}", theme.nav_bar_glow_enabled.value()),
            format!("{:?}", theme.nav_bar_style.value()),
            format!("{:?}", app.social.poster_card_style_repository.ui_state.value()),
            format!("{:?}", app.home.custom_poster_url_repository.pattern.value()),
            format!("{:?}", app.home.custom_poster_url_repository.enabled_screens.value()),
            format!("{:?}", app.social.card_depth_style_repository.ui_state.value()),
            format!("{:?}", app.player_settings.player_settings_repository.ui_state.value()),
            format!("{:?}", app.streams.stream_badge_settings_repository.ui_state.value()),
            format!("{:?}", app.debrid.p2p_settings_repository.ui_state.value()),
            format!("{:?}", app.debrid.debrid_settings_repository.ui_state.value()),
            format!("{:?}", app.metadata.tmdb_settings_repository.ui_state.value()),
            format!("{:?}", app.metadata.mdb_list_settings_repository.ui_state.value()),
            format!("{:?}", app.content.meta_screen_settings_repository.ui_state.value()),
            format!("{:?}", app.home.collection_mobile_settings_repository.ui_state.value()),
            format!("{:?}", app.watch.continue_watching_preferences_repository.ui_state.value()),
            format!("{:?}", app.tracking.tracking_settings_repository.ui_state.value()),
            format!("{:?}", app.social.episode_release_notifications_repository.ui_state.value().is_enabled),
        ]
        .join("||")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProfileSyncStep {
    Addons, Plugins, ProfileSettings, ProviderCredentials, Library, WatchSource, Collections, HomeCatalogSettings, MediaServers, WatchActivity,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ProfileSyncResult { pub failed_steps: BTreeSet<ProfileSyncStep> }
impl ProfileSyncResult { pub fn succeeded(&self) -> bool { self.failed_steps.is_empty() } }

const FOREGROUND_PULL_DELAY_MS: u64 = 2500;
const FOREGROUND_ACTIVITY_PULL_MIN_INTERVAL_MS: i64 = 2 * 60_000;
const FULL_PULL_MIN_INTERVAL_MS: i64 = 10_000;
const PERIODIC_NUVIO_SYNC_PULL_INTERVAL_MS: u64 = 15 * 60_000;

#[derive(Clone, Copy, PartialEq)]
enum ProfileSyncRequestKind {
    Activity,
    Full,
}

#[derive(Clone, Copy, Default)]
struct ProfilePullFreshness {
    profile_id: Option<i32>,
    completed_at_ms: i64,
}
impl ProfilePullFreshness {
    fn is_recent(&self, profile_id: i32, min_interval_ms: i64) -> bool {
        self.profile_id == Some(profile_id) && now_millis() - self.completed_at_ms < min_interval_ms
    }
    fn record_if_successful(&mut self, profile_id: i32, result: &ProfileSyncResult) {
        if result.succeeded() {
            *self = Self { profile_id: Some(profile_id), completed_at_ms: now_millis() };
        }
    }
}

struct SyncRequest {
    profile_id: i32,
    kind: ProfileSyncRequestKind,
    job: JoinHandle<()>,
}

#[derive(Default)]
struct PullState {
    request: Option<SyncRequest>,
    foreground: Option<(i32, JoinHandle<()>)>,
    periodic: Option<(i32, JoinHandle<()>)>,
    activity_freshness: ProfilePullFreshness,
    full_freshness: ProfilePullFreshness,
}

/// Lets the watch source move by itself again, also when the sync is cancelled half way.
struct ResumeTransitions(Arc<crate::app::App>);
impl Drop for ResumeTransitions {
    fn drop(&mut self) {
        self.0.watch.watch_progress_source_coordinator.resume_automatic_transitions();
    }
}

fn record_step(failed: &mut BTreeSet<ProfileSyncStep>, step: ProfileSyncStep, result: anyhow::Result<()>) {
    if let Err(error) = result {
        log::line("SyncManager", &format!("Profile sync step {step:?} failed: {error}"));
        failed.insert(step);
    }
}

async fn refresh_watch_source(app: &crate::app::App, profile_id: i32, force: bool) -> anyhow::Result<()> {
    let result = app.watch.watch_progress_source_coordinator.refresh_active_source(profile_id, force).await;
    anyhow::ensure!(
        result.succeeded(),
        "Active watch source refresh was incomplete: progress={} watched={}",
        result.progress_refreshed,
        result.watched_history_refreshed
    );
    Ok(())
}

async fn run_ordered_profile_sync(app: &crate::app::App, profile_id: i32) -> ProfileSyncResult {
    let mut failed = BTreeSet::new();
    app.account.profile_settings_sync.pull(profile_id).await;
    let credentials = app.account.provider_credential_sync.sync_from_remote(profile_id).await.map(|_| ());
    record_step(&mut failed, ProfileSyncStep::ProviderCredentials, credentials);
    record_step(&mut failed, ProfileSyncStep::Addons, app.content.addon_repository.pull_from_server(profile_id).await);
    record_step(&mut failed, ProfileSyncStep::Plugins, app.streams.plugin_repository.pull_from_server(profile_id).await);
    let (_, watch, collections, home, servers) = tokio::join!(
        app.library.library_repository.pull_from_server(profile_id, TrackingRefreshIntent::Automatic),
        refresh_watch_source(app, profile_id, true),
        app.home.collection_sync_service.pull_from_server(profile_id),
        app.home.home_catalog_settings_sync_service.pull_from_server(profile_id),
        app.account.media_server_sync.sync_from_remote(profile_id),
    );
    record_step(&mut failed, ProfileSyncStep::WatchSource, watch);
    record_step(&mut failed, ProfileSyncStep::Collections, collections);
    record_step(&mut failed, ProfileSyncStep::HomeCatalogSettings, home);
    record_step(&mut failed, ProfileSyncStep::MediaServers, servers.map(|_| ()));
    ProfileSyncResult { failed_steps: failed }
}

async fn run_activity_profile_sync(
    app: &crate::app::App,
    profile_id: i32,
    pull_library: bool,
    pull_watch_activity: bool,
) -> ProfileSyncResult {
    let mut failed = BTreeSet::new();
    let library = async {
        if pull_library {
            app.library.library_repository.pull_from_server(profile_id, TrackingRefreshIntent::Automatic).await;
        }
    };
    let watch = async {
        if pull_watch_activity { refresh_watch_source(app, profile_id, false).await } else { Ok(()) }
    };
    let (_, watch) = tokio::join!(library, watch);
    record_step(&mut failed, ProfileSyncStep::WatchSource, watch);
    ProfileSyncResult { failed_steps: failed }
}

pub struct SyncManager {
    core: Arc<Core>,
    state: parking_lot::Mutex<PullState>,
}
impl SyncManager {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: Default::default() } }

    pub fn cancel_account_sync(&self) {
        {
            let mut state = self.state.lock();
            if let Some(request) = state.request.take() {
                request.job.abort();
            }
            if let Some((_, job)) = state.foreground.take() {
                job.abort();
            }
            state.activity_freshness = Default::default();
            state.full_freshness = Default::default();
        }
        self.stop_periodic_nuvio_sync_pull();
    }

    fn signed_in(&self) -> bool {
        matches!(
            self.core.app().account.auth_repository.state.value(),
            AuthState::Authenticated { is_anonymous: false, .. }
        )
    }

    fn is_active_profile(&self, profile_id: i32) -> bool {
        self.core.app().account.profile_repository.active_profile_id() == profile_id
    }

    pub fn request_foreground_pull(&self, profile_id: i32) {
        if !self.signed_in() {
            return;
        }
        let mut state = self.state.lock();
        if state.activity_freshness.is_recent(profile_id, FOREGROUND_ACTIVITY_PULL_MIN_INTERVAL_MS) {
            return;
        }
        if state.foreground.as_ref().is_some_and(|(id, job)| *id == profile_id && !job.is_finished()) {
            return;
        }
        if let Some((_, previous)) = state.foreground.take() {
            previous.abort();
        }
        let app = self.core.app();
        let job = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(FOREGROUND_PULL_DELAY_MS)).await;
            let manager = &app.account.sync_manager;
            let recent = manager
                .state
                .lock()
                .activity_freshness
                .is_recent(profile_id, FOREGROUND_ACTIVITY_PULL_MIN_INTERVAL_MS);
            if !recent && manager.is_active_profile(profile_id) {
                manager.start_activity_profile_pull(profile_id, true, true);
            }
        });
        state.foreground = Some((profile_id, job));
    }

    /// Kotlin ProfileSyncRequestGate: one sync at a time; a full one replaces an activity one.
    fn launch(&self, profile_id: i32, kind: ProfileSyncRequestKind, spawn: impl FnOnce() -> JoinHandle<()>) {
        let mut state = self.state.lock();
        if let Some(active) = state.request.as_ref().filter(|r| !r.job.is_finished()) {
            if active.profile_id == profile_id
                && (active.kind == ProfileSyncRequestKind::Full || kind == ProfileSyncRequestKind::Activity)
            {
                return;
            }
            active.job.abort();
        }
        state.request = Some(SyncRequest { profile_id, kind, job: spawn() });
    }

    pub fn pull_all_for_profile(&self, profile_id: i32) {
        if !self.signed_in() || !self.is_active_profile(profile_id) {
            return;
        }
        if self.state.lock().full_freshness.is_recent(profile_id, FULL_PULL_MIN_INTERVAL_MS) {
            return;
        }
        let app = self.core.app();
        self.launch(profile_id, ProfileSyncRequestKind::Full, move || {
            tokio::spawn(async move {
                let manager = &app.account.sync_manager;
                if !manager.signed_in() || !manager.is_active_profile(profile_id) {
                    return;
                }
                app.watch.watch_progress_source_coordinator.pause_automatic_transitions();
                let result = {
                    let _resume = ResumeTransitions(app.clone());
                    run_ordered_profile_sync(&app, profile_id).await
                };
                let mut state = manager.state.lock();
                state.activity_freshness.record_if_successful(profile_id, &result);
                state.full_freshness.record_if_successful(profile_id, &result);
            })
        });
    }

    pub fn pull_activity_for_profile(&self, profile_id: i32) {
        self.start_activity_profile_pull(profile_id, true, true);
    }

    fn start_activity_profile_pull(&self, profile_id: i32, pull_library: bool, pull_watch_activity: bool) {
        if !self.signed_in() || !self.is_active_profile(profile_id) {
            return;
        }
        let app = self.core.app();
        self.launch(profile_id, ProfileSyncRequestKind::Activity, move || {
            tokio::spawn(async move {
                let manager = &app.account.sync_manager;
                if !manager.signed_in() || !manager.is_active_profile(profile_id) {
                    return;
                }
                let result = run_activity_profile_sync(&app, profile_id, pull_library, pull_watch_activity).await;
                manager.state.lock().activity_freshness.record_if_successful(profile_id, &result);
            })
        });
    }

    pub fn start_periodic_nuvio_sync_pull(&self, profile_id: i32) {
        if !self.signed_in() {
            self.stop_periodic_nuvio_sync_pull();
            return;
        }
        let mut state = self.state.lock();
        if state.periodic.as_ref().is_some_and(|(id, job)| *id == profile_id && !job.is_finished()) {
            return;
        }
        if let Some((_, previous)) = state.periodic.take() {
            previous.abort();
        }
        let app = self.core.app();
        let job = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(PERIODIC_NUVIO_SYNC_PULL_INTERVAL_MS)).await;
                let manager = &app.account.sync_manager;
                if !manager.signed_in() || !manager.is_active_profile(profile_id) {
                    continue;
                }
                app.tracking.tracking_provider_registry.ensure_loaded();
                app.tracking.tracking_settings_repository.ensure_loaded();
                let settings = app.tracking.tracking_settings_repository.ui_state.value();
                let authenticated = |id| app.tracking.tracking_provider_registry.is_authenticated(id);
                let library = effective_library_source_mode(settings.library_source_mode, authenticated) == LibrarySourceMode::Local;
                let progress = effective_watch_progress_source(settings.watch_progress_source, authenticated)
                    == WatchProgressSource::NuvioSync;
                if library || progress {
                    manager.start_activity_profile_pull(profile_id, library, progress);
                }
            }
        });
        state.periodic = Some((profile_id, job));
    }

    pub fn stop_periodic_nuvio_sync_pull(&self) {
        if let Some((_, job)) = self.state.lock().periodic.take() {
            job.abort();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AppVisibility { #[default] Foreground, Background }

pub struct AppForegroundMonitor {
    pub visibility: StateFlow<AppVisibility>,
}
impl AppForegroundMonitor {
    pub fn new() -> Self { Self { visibility: StateFlow::new(AppVisibility::Foreground) } }
    pub fn set_visibility(&self, visibility: AppVisibility) { self.visibility.set(visibility) }
}
impl Default for AppForegroundMonitor { fn default() -> Self { Self::new() } }

const PROVIDER_CREDENTIAL_PUSH_DEBOUNCE_MS: u64 = 500;

const PENDING_PROVIDER_CREDENTIALS_STORE: &str = "nuvio_pending_provider_credentials";

#[derive(Clone, Debug, PartialEq)]
struct ProviderCredentialValue {
    provider: String,
    field: &'static str,
    value: String,
}

#[derive(Clone, Debug, PartialEq)]
struct ProviderCredentialSnapshot {
    profile_id: i32,
    values: Vec<ProviderCredentialValue>,
}

impl ProviderCredentialSnapshot {
    fn with_values(&self, values: Vec<ProviderCredentialValue>) -> Self { Self { profile_id: self.profile_id, values } }

    fn merge_remote(&self, rows: &[SupabaseProviderCredential], preserve_missing: bool) -> anyhow::Result<Self> {
        let mut values = Vec::with_capacity(self.values.len());
        for local in &self.values {
            let remote = rows.iter().rev().find(|row| row.provider.to_lowercase() == local.provider.to_lowercase());
            let mut next = local.clone();
            match remote {
                None if preserve_missing => {}
                None => next.value = String::new(),
                Some(remote) => {
                    let element = remote
                        .credential_json
                        .get(local.field)
                        .filter(|v| !v.is_object() && !v.is_array())
                        .ok_or_else(|| anyhow::anyhow!("Invalid credential payload for {}", local.provider))?;
                    let value = content(element)
                        .ok_or_else(|| anyhow::anyhow!("Invalid credential value for {}", local.provider))?;
                    next.value = value.trim().to_string();
                }
            }
            values.push(next);
        }
        Ok(self.with_values(values))
    }
}

#[derive(serde::Deserialize)]
struct SupabaseProviderCredential {
    provider: String,
    credential_json: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ProviderCredentialScope {
    user_id: String,
    profile_id: i32,
}

#[derive(Default)]
struct ProviderCredentialState {
    observed: HashMap<i32, ProviderCredentialSnapshot>,
    baseline: HashMap<ProviderCredentialScope, ProviderCredentialSnapshot>,
}

fn pending_credential_key(profile_id: i32, provider: &str) -> String {
    profile_key(&format!("pending_{provider}"), profile_id)
}

pub struct ProviderCredentialSync {
    core: Arc<Core>,
    sync_mutex: tokio::sync::Mutex<()>,
    state: parking_lot::Mutex<ProviderCredentialState>,
    observe_job: parking_lot::Mutex<Option<JoinHandle<()>>>,
    is_applying_remote: AtomicBool,
}
impl ProviderCredentialSync {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            sync_mutex: tokio::sync::Mutex::new(()),
            state: Default::default(),
            observe_job: Default::default(),
            is_applying_remote: AtomicBool::new(false),
        }
    }

    /// Called while the profile settings lock is held, before the credential is changed.
    pub fn record_local_edit(&self, provider: &str, value: &str) {
        if !self.is_applying_remote.load(Ordering::SeqCst) {
            let profile_id = self.core.app().account.profile_repository.active_profile_id();
            self.pending_put(profile_id, provider, value);
        }
    }

    fn pending_get(&self, profile_id: i32, provider: &str) -> Option<String> {
        self.core.storage.store(PENDING_PROVIDER_CREDENTIALS_STORE).get_string(&pending_credential_key(profile_id, provider))
    }
    fn pending_put(&self, profile_id: i32, provider: &str, value: &str) {
        self.core
            .storage
            .store(PENDING_PROVIDER_CREDENTIALS_STORE)
            .put_string(&pending_credential_key(profile_id, provider), Some(value));
    }
    fn pending_clear_if_matches(&self, profile_id: i32, provider: &str, value: &str) {
        let key = pending_credential_key(profile_id, provider);
        let _ = self.core.storage.store(PENDING_PROVIDER_CREDENTIALS_STORE).update(|edit| {
            if edit.get_string(&key).as_deref() == Some(value) {
                edit.remove(&key);
            }
            Ok::<_, ()>(())
        });
    }

    pub fn start_observing(&self) {
        let mut job = self.observe_job.lock();
        if job.as_ref().is_some_and(|job| !job.is_finished()) {
            return;
        }
        self.ensure_repositories_loaded();
        let app = self.core.app();
        *job = Some(tokio::spawn(async move {
            let mut profile = app.account.profile_repository.state.subscribe();
            let mut debrid = app.debrid.debrid_settings_repository.ui_state.subscribe();
            let mut tmdb = app.metadata.tmdb_settings_repository.ui_state.subscribe();
            let mut mdb_list = app.metadata.mdb_list_settings_repository.ui_state.subscribe();
            let mut player = app.player_settings.player_settings_repository.ui_state.subscribe();
            macro_rules! any_change {
                () => {
                    tokio::select! {
                        r = profile.changed() => r,
                        r = debrid.changed() => r,
                        r = tmdb.changed() => r,
                        r = mdb_list.changed() => r,
                        r = player.changed() => r,
                    }
                };
            }
            let sync = &app.account.provider_credential_sync;
            let mut last: Option<ProviderCredentialSnapshot> = None;
            loop {
                // Debounce: wait until nothing has changed for a while.
                loop {
                    tokio::select! {
                        changed = async { any_change!() } => if changed.is_err() { return },
                        _ = tokio::time::sleep(Duration::from_millis(PROVIDER_CREDENTIAL_PUSH_DEBOUNCE_MS)) => break,
                    }
                }
                let snapshot = sync.build_snapshot(
                    app.account.profile_repository.active_profile_id(),
                    &debrid.borrow_and_update().clone(),
                    &tmdb.borrow_and_update().api_key.clone(),
                    &mdb_list.borrow_and_update().api_key.clone(),
                    &player.borrow_and_update().clone(),
                );
                profile.borrow_and_update();
                if last.as_ref() != Some(&snapshot) {
                    last = Some(snapshot.clone());
                    sync.handle_local_snapshot(snapshot).await;
                }
                if any_change!().is_err() {
                    return;
                }
            }
        }));
    }

    pub fn clear_account_state(&self) {
        if let Some(job) = self.observe_job.lock().take() {
            job.abort();
        }
        let mut state = self.state.lock();
        state.observed.clear();
        state.baseline.clear();
    }

    pub fn on_profile_changed(&self) {
        if !self.observe_job.lock().as_ref().is_some_and(|job| !job.is_finished()) {
            return;
        }
        self.ensure_repositories_loaded();
        let profile_id = self.core.app().account.profile_repository.active_profile_id();
        let Some(snapshot) = self.current_snapshot(profile_id) else { return };
        let scope = self.current_scope(profile_id);
        let mut state = self.state.lock();
        state.observed.insert(profile_id, snapshot.clone());
        if let Some(scope) = scope {
            state.baseline.insert(scope, snapshot);
        }
    }

    pub async fn sync(&self, profile_id: i32) {
        // Failures are logged inside.
        let _ = self.sync_from_remote(profile_id).await;
    }

    /// Kotlin `syncFromRemote`: true when the cloud copy changed something here.
    pub async fn sync_from_remote(&self, profile_id: i32) -> anyhow::Result<bool> {
        let _guard = self.sync_mutex.lock().await;
        self.ensure_repositories_loaded();
        let Some(scope) = self.current_scope(profile_id) else { return Ok(false) };
        match self.sync_locked(profile_id, &scope).await {
            Ok(applied) => Ok(applied),
            Err(error) => {
                self.core.app().account.auth_repository.sign_out_if_session_invalid(&error, "Provider credential sync").await;
                log::line("ProviderCredentialSync", &format!("Provider credential sync failed for profile {profile_id}: {error}"));
                Err(error)
            }
        }
    }

    async fn sync_locked(&self, profile_id: i32, scope: &ProviderCredentialScope) -> anyhow::Result<bool> {
        let app = self.core.app();
        let guard = &app.account.profile_repository.settings_guard;
        let (token, local) = guard.capture(|| app.account.profile_repository.active_profile_id(), || -> anyhow::Result<_> {
            let Some(current) = self.current_snapshot(profile_id) else { return Ok(None) };
            let pending: Vec<_> = current
                .values
                .iter()
                .filter_map(|credential| {
                    self.pending_get(profile_id, &credential.provider)
                        .map(|value| ProviderCredentialValue { value, ..credential.clone() })
                })
                .collect();
            if !pending.is_empty() {
                self.apply_remote(&current.with_values(pending), scope)?;
            }
            Ok(self.current_snapshot(profile_id))
        });
        let Some(local) = local? else { return Ok(false) };
        if token.profile_id != profile_id {
            return Ok(false);
        }
        // A local edit must reach the server before its older value can be pulled.
        if let Some(pending_key) = app.metadata.tmdb_settings_storage.load_pending_api_key(profile_id) {
            if let Some(pending) = local.values.iter().find(|v| v.provider == "tmdb").filter(|v| v.value == pending_key) {
                self.push_snapshot(&local.with_values(vec![pending.clone()])).await?;
                self.require_current_scope(scope)?;
                guard.run_if_current(token, || app.account.profile_repository.active_profile_id(), || {
                    app.metadata.tmdb_settings_storage.clear_pending_api_key(profile_id, &pending_key)
                });
            }
        }
        let pending: Vec<_> = local
            .values
            .iter()
            .filter(|v| self.pending_get(profile_id, &v.provider).as_deref() == Some(v.value.as_str()))
            .cloned()
            .collect();
        if !pending.is_empty() {
            self.push_snapshot(&local.with_values(pending.clone())).await?;
            self.require_current_scope(scope)?;
            guard.run_if_current(token, || app.account.profile_repository.active_profile_id(), || {
                for v in &pending {
                    self.pending_clear_if_matches(profile_id, &v.provider, &v.value);
                }
            });
        }
        let rows = self.pull_rows(profile_id).await?;
        self.require_current_scope(scope)?;
        // A key saved while offline (or immediately before closing) may not have a cloud row yet.
        // Desktop disconnects push explicit empty-value tombstones; absence is not a disconnect.
        if self.current_snapshot(profile_id).as_ref() != Some(&local) {
            return Ok(false);
        }
        let remote = local.merge_remote(&rows, true)?;
        let applied = remote != local;
        if applied {
            let unchanged = guard.run_if_current(token, || app.account.profile_repository.active_profile_id(), || -> anyhow::Result<bool> {
                if self.current_snapshot(profile_id).as_ref() != Some(&local) {
                    return Ok(false);
                }
                self.apply_remote(&remote, scope)?;
                Ok(true)
            });
            if !matches!(unchanged.transpose()?, Some(true)) {
                return Ok(false);
            }
        }
        self.require_current_scope(scope)?;
        let remote_providers: HashSet<String> = rows.iter().map(|row| row.provider.to_lowercase()).collect();
        let unsynced: Vec<_> = remote
            .values
            .iter()
            .filter(|v| !v.value.trim().is_empty() && !remote_providers.contains(&v.provider.to_lowercase()))
            .cloned()
            .collect();
        if !unsynced.is_empty() {
            self.push_snapshot(&remote.with_values(unsynced)).await?;
        }
        self.require_current_scope(scope)?;
        let mut state = self.state.lock();
        state.observed.insert(profile_id, remote.clone());
        state.baseline.insert(scope.clone(), remote);
        Ok(applied)
    }

    async fn push_snapshot(&self, snapshot: &ProviderCredentialSnapshot) -> anyhow::Result<()> {
        let credentials: Vec<Value> = snapshot
            .values
            .iter()
            .map(|credential| {
                let mut json = Map::new();
                json.insert(credential.field.to_string(), Value::from(credential.value.trim()));
                json!({ "provider": credential.provider, "credential_json": Value::Object(json) })
            })
            .collect();
        let mut params = Map::new();
        params.insert("p_profile_id".to_string(), Value::from(snapshot.profile_id));
        params.insert("p_credentials".to_string(), Value::Array(credentials));
        put_sync_origin_client_id(&self.core.app(), &mut params);
        self.core.supabase.rpc("sync_push_provider_credentials", Value::Object(params)).await?;
        Ok(())
    }

    async fn pull_rows(&self, profile_id: i32) -> anyhow::Result<Vec<SupabaseProviderCredential>> {
        let rows = self
            .core
            .supabase
            .rpc("sync_pull_provider_credentials", json!({ "p_profile_id": profile_id }))
            .await?;
        Ok(serde_json::from_value(rows)?)
    }

    fn current_snapshot(&self, profile_id: i32) -> Option<ProviderCredentialSnapshot> {
        let app = self.core.app();
        app.account.profile_repository.settings_guard.with_lock(|| {
            if app.account.profile_repository.active_profile_id() != profile_id {
                return None;
            }
            let snapshot = self.build_snapshot(
                profile_id,
                &app.debrid.debrid_settings_repository.snapshot(),
                &app.metadata.tmdb_settings_repository.snapshot().api_key,
                &app.metadata.mdb_list_settings_repository.snapshot().api_key,
                &app.player_settings.player_settings_repository.ui_state.value(),
            );
            (app.account.profile_repository.active_profile_id() == profile_id).then_some(snapshot)
        })
    }

    fn build_snapshot(
        &self,
        profile_id: i32,
        debrid: &crate::debrid::DebridSettings,
        tmdb_api_key: &str,
        mdb_list_api_key: &str,
        player: &crate::player_settings::PlayerSettingsUiState,
    ) -> ProviderCredentialSnapshot {
        let value = |provider: String, field: &'static str, value: &str| ProviderCredentialValue {
            provider,
            field,
            value: value.trim().to_string(),
        };
        let mut values: Vec<_> = crate::debrid::DebridProviders::all()
            .into_iter()
            .map(|p| value(format!("debrid:{}", p.id), "api_key", &debrid.api_key_for(Some(p.id.as_str()))))
            .collect();
        values.push(value("tmdb".into(), "api_key", tmdb_api_key));
        values.push(value("mdblist".into(), "api_key", mdb_list_api_key));
        values.push(value("animeskip".into(), "client_id", &player.anime_skip_client_id));
        values.push(value("introdb".into(), "api_key", &player.intro_db_api_key));
        ProviderCredentialSnapshot { profile_id, values }
    }

    fn apply_remote(&self, snapshot: &ProviderCredentialSnapshot, expected: &ProviderCredentialScope) -> anyhow::Result<()> {
        let app = self.core.app();
        self.is_applying_remote.store(true, Ordering::SeqCst);
        let result = snapshot.values.iter().try_for_each(|credential| {
            self.require_current_scope(expected)?;
            let value = credential.value.clone();
            if let Some(id) = credential.provider.strip_prefix("debrid:") {
                app.debrid.debrid_settings_repository.set_provider_api_key(id, &value);
            } else {
                match credential.provider.as_str() {
                    "tmdb" => app.metadata.tmdb_settings_repository.set_api_key_from_sync(&value),
                    "mdblist" => app.metadata.mdb_list_settings_repository.set_api_key(&value),
                    "animeskip" => app.player_settings.player_settings_repository.set_anime_skip_client_id(value),
                    "introdb" => app.player_settings.player_settings_repository.set_intro_db_api_key(value),
                    _ => {}
                }
            }
            anyhow::Ok(())
        });
        self.is_applying_remote.store(false, Ordering::SeqCst);
        result
    }

    async fn handle_local_snapshot(&self, snapshot: ProviderCredentialSnapshot) {
        if self.is_applying_remote.load(Ordering::SeqCst) {
            return;
        }
        let _guard = self.sync_mutex.lock().await;
        let app = self.core.app();
        let profile_id = snapshot.profile_id;
        if app.account.profile_repository.active_profile_id() != profile_id {
            return;
        }
        if self.current_snapshot(profile_id).as_ref() != Some(&snapshot) {
            return;
        }
        let previous = self.state.lock().observed.insert(profile_id, snapshot.clone());
        let Some(scope) = self.current_scope(profile_id) else { return };
        let Some(previous) = previous else {
            self.state.lock().baseline.entry(scope).or_insert(snapshot);
            return;
        };
        if previous == snapshot {
            return;
        }
        let baseline = self.state.lock().baseline.entry(scope.clone()).or_insert(previous).clone();
        if baseline == snapshot {
            return;
        }
        if let Err(error) = self.push_snapshot(&snapshot).await {
            app.account.auth_repository.sign_out_if_session_invalid(&error, "Provider credential push").await;
            log::line("ProviderCredentialSync", &format!("Failed to push provider credentials for profile {profile_id}: {error}"));
            return;
        }
        app.account.profile_repository.settings_guard.with_lock(|| {
            if app.account.profile_repository.active_profile_id() == profile_id {
                if let Some(tmdb) = snapshot.values.iter().find(|v| v.provider == "tmdb") {
                    app.metadata.tmdb_settings_storage.clear_pending_api_key(profile_id, &tmdb.value);
                }
                for v in &snapshot.values {
                    self.pending_clear_if_matches(profile_id, &v.provider, &v.value);
                }
            }
        });
        self.state.lock().baseline.insert(scope, snapshot);
    }

    fn current_scope(&self, profile_id: i32) -> Option<ProviderCredentialScope> {
        let app = self.core.app();
        match app.account.auth_repository.state.value() {
            AuthState::Authenticated { user_id, is_anonymous: false, .. }
                if app.account.profile_repository.active_profile_id() == profile_id =>
            {
                Some(ProviderCredentialScope { user_id, profile_id })
            }
            _ => None,
        }
    }

    fn require_current_scope(&self, expected: &ProviderCredentialScope) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.current_scope(expected.profile_id).as_ref() == Some(expected),
            "Provider credential sync target changed"
        );
        Ok(())
    }

    fn ensure_repositories_loaded(&self) {
        let app = self.core.app();
        app.debrid.debrid_settings_repository.ensure_loaded();
        app.metadata.tmdb_settings_repository.ensure_loaded();
        app.metadata.mdb_list_settings_repository.ensure_loaded();
        app.player_settings.player_settings_repository.ensure_loaded();
    }
}

const MEDIA_SERVER_PUSH_DEBOUNCE_MS: u64 = 500;

pub struct MediaServerSync {
    core: Arc<Core>,
    sync_mutex: tokio::sync::Mutex<()>,
    observe_job: parking_lot::Mutex<Option<JoinHandle<()>>>,
    refused_types: RefusedServerTypes,
}
impl MediaServerSync {
    pub fn new(core: Arc<Core>) -> Self {
        let clock_start = std::time::Instant::now();
        Self {
            core,
            sync_mutex: tokio::sync::Mutex::new(()),
            observe_job: Default::default(),
            refused_types: RefusedServerTypes::new(Box::new(move || clock_start.elapsed().as_millis() as i64)),
        }
    }

    pub fn start_observing(&self) {
        let mut job = self.observe_job.lock();
        if job.as_ref().is_some_and(|job| !job.is_finished()) {
            return;
        }
        let app = self.core.app();
        let mut changes = app.servers.server_repository.local_changes.subscribe();
        *job = Some(tokio::spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            let this = &app.account.media_server_sync;
            loop {
                let mut profile_id = match changes.recv().await {
                    Ok(id) => id,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                while let Ok(Ok(id)) =
                    tokio::time::timeout(Duration::from_millis(MEDIA_SERVER_PUSH_DEBOUNCE_MS), changes.recv()).await
                {
                    profile_id = id;
                }
                let result = {
                    let _guard = this.sync_mutex.lock().await;
                    this.sync_locked(profile_id, true).await
                };
                if let Err(error) = result {
                    app.account.auth_repository.sign_out_if_session_invalid(&error, "Media server push").await;
                    log::line("MediaServerSync", &format!("Failed to push media servers for profile {profile_id}: {error}"));
                }
            }
        }));
    }

    pub fn clear_account_state(&self) {
        if let Some(job) = self.observe_job.lock().take() {
            job.abort();
        }
    }

    pub async fn sync(&self, profile_id: i32) {
        // Failures are logged inside.
        let _ = self.sync_from_remote(profile_id).await;
    }

    pub async fn sync_from_remote(&self, profile_id: i32) -> anyhow::Result<bool> {
        let _guard = self.sync_mutex.lock().await;
        match self.sync_locked(profile_id, false).await {
            Ok(changed) => Ok(changed),
            Err(error) => {
                self.core.app().account.auth_repository.sign_out_if_session_invalid(&error, "Media server sync").await;
                log::line("MediaServerSync", &format!("Media server sync failed for profile {profile_id}: {error}"));
                Err(error)
            }
        }
    }

    async fn sync_locked(&self, profile_id: i32, push_only: bool) -> anyhow::Result<bool> {
        if !self.can_sync(profile_id) {
            return Ok(false);
        }
        let app = self.core.app();
        let repository = &app.servers.server_repository;
        let Some(local) = repository.sync_snapshot(profile_id) else { return Ok(false) };
        if local.synced_keys.is_some() && (push_only || local.pending_push) {
            if local.pending_push {
                self.push(local).await?;
            }
            return Ok(false);
        }
        let remote = self.pull(profile_id).await?;
        if !self.can_sync(profile_id) {
            return Ok(false);
        }
        let Some(remote) = remote else {
            if !local.servers.is_empty() || local.pending_push {
                self.push(local).await?;
            }
            return Ok(false);
        };
        let merged = merge_synced_servers(&local.servers, &remote, local.synced_keys.as_ref());
        let remote_keys: BTreeSet<String> =
            remote.iter().map(|s| server_key(&s.provider_id, &s.remote_server_id, &s.remote_user_id)).collect();
        if !repository.apply_sync(&local, &merged, &remote_keys) {
            return Ok(false);
        }
        let has_new = merged.iter().any(|s| {
            !remote_keys.contains(&server_key(&s.provider_id, &s.remote_server_id, &s.remote_user_id))
                && !self.refused_types.is_refused(&s.provider_id)
        });
        if has_new {
            if let Some(snapshot) = repository.sync_snapshot(profile_id) {
                self.push(snapshot).await?;
            }
        }
        Ok(merged != local.servers)
    }

    async fn pull(&self, profile_id: i32) -> anyhow::Result<Option<Vec<SyncedServer>>> {
        let response = self
            .core
            .supabase
            .rpc("sync_pull_media_servers", json!({ "p_profile_id": profile_id }))
            .await?;
        let Some(row) = first_row(&response)? else { return Ok(None) };
        match row.get("servers_json") {
            None => Ok(Some(Vec::new())),
            Some(servers) => Ok(Some(serde_json::from_value(servers.clone())?)),
        }
    }

    async fn push(&self, snapshot: ServerSyncSnapshot) -> anyhow::Result<()> {
        let app = self.core.app();
        let target = app.clone();
        let uploaded = self
            .refused_types
            .upload(snapshot, move |allowed: ServerSyncSnapshot| {
                let app = target.clone();
                async move {
                    let mut params = Map::new();
                    params.insert("p_profile_id".to_string(), Value::from(allowed.profile_id));
                    params.insert("p_servers".to_string(), to_sync_payload(&allowed.servers));
                    put_sync_origin_client_id(&app, &mut params);
                    app.core.supabase.rpc("sync_push_media_servers", Value::Object(params)).await?;
                    anyhow::Ok(())
                }
            })
            .await?;
        app.servers.server_repository.mark_pushed(&uploaded);
        Ok(())
    }

    fn can_sync(&self, profile_id: i32) -> bool {
        let app = self.core.app();
        if !app.core.server_configuration.active.value().capabilities.media_server_sync {
            return false;
        }
        matches!(app.account.auth_repository.state.value(), AuthState::Authenticated { is_anonymous: false, .. })
            && app.account.profile_repository.active_profile_id() == profile_id
    }
}

/// Ports of ProfileSettingsGuardTest, ProfileSettingsCredentialPolicyTest, UnsentSettingsPolicyTest and
/// ProviderCredentialModelsTest (the parts that need no server).
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("object")
    }

    #[test]
    fn guard_refuses_an_old_answer_after_leaving_and_returning_to_a_profile() {
        let profile = Cell::new(1);
        let guard = ProfileSettingsGuard::new();
        let (token, _) = guard.capture(|| profile.get(), || "profile-1-settings");
        guard.switching(|| profile.set(2));
        guard.switching(|| profile.set(1));
        assert!(guard.run_if_current(token, || profile.get(), || ()).is_none());
    }

    #[test]
    fn guard_commits_only_the_current_profile() {
        let profile = Cell::new(1);
        let guard = ProfileSettingsGuard::new();
        let (old, _) = guard.capture(|| profile.get(), || "A");
        guard.switching(|| profile.set(2));
        assert!(guard.run_if_current(old, || profile.get(), || ()).is_none());
        let (current, value) = guard.capture(|| profile.get(), || "B");
        assert_eq!(guard.run_if_current(current, || profile.get(), || value), Some("B"));
    }

    #[test]
    fn older_blobs_keep_configured_switches_but_explicit_false_wins() {
        for (feature, enabled, module) in [
            (TMDB_FEATURE, "tmdb_enabled", "tmdb_use_credits"),
            (MDBLIST_FEATURE, "mdblist_enabled", "mdblist_use_tomatoes"),
            (DEBRID_FEATURE, "debrid_enabled", "debrid_cloud_library_enabled"),
            (PLAYER_FEATURE, "animeskip_enabled", "skip_intro_enabled"),
        ] {
            let local = map(json!({ enabled: encode_sync_boolean(true), module: encode_sync_boolean(false) }));
            assert_eq!(preserving_local_profile_credentials(feature, Map::new(), local.clone()), local, "{feature}");
            let remote = map(json!({ enabled: encode_sync_boolean(false) }));
            let merged = preserving_local_profile_credentials(feature, remote, local);
            assert_eq!(decode_sync_boolean(&merged, enabled), Some(false), "{feature}");
            assert_eq!(decode_sync_boolean(&merged, module), Some(false), "{feature}");
        }
    }

    #[test]
    fn credentials_never_travel_with_profile_settings() {
        let payload = map(json!({
            "debrid_enabled": true, "debrid_torbox_api_key": "secret", "debrid_premiumize_api_key": "secret",
        }));
        assert_eq!(without_profile_credentials(DEBRID_FEATURE, payload), map(json!({ "debrid_enabled": true })));

        let remote = map(json!({ "mdblist_enabled": true, "mdblist_api_key": "remote" }));
        let merged = preserving_local_profile_credentials(MDBLIST_FEATURE, remote, map(json!({ "mdblist_api_key": "local" })));
        assert_eq!(merged.get("mdblist_api_key"), Some(&json!("local")));
        assert_eq!(merged.get("mdblist_enabled"), Some(&json!(true)));

        let remote = map(json!({ "tmdb_enabled": true, "tmdb_api_key": "remote" }));
        let local = map(json!({ "tmdb_api_key": "local" }));
        let merged = preserving_local_profile_credentials(TMDB_FEATURE, remote, local.clone());
        assert!(!merged.contains_key("tmdb_api_key"));
        assert_eq!(merged.get("tmdb_enabled"), Some(&json!(true)));
        assert!(!without_profile_credentials(TMDB_FEATURE, local).contains_key("tmdb_api_key"));
    }

    fn edited_at() -> i64 {
        iso_to_millis("2026-01-02T12:00:00Z").unwrap()
    }

    #[test]
    fn the_newer_settings_change_wins() {
        let edited = Some(edited_at());
        assert!(keep_unsent_settings(edited, Some("2026-01-02T11:00:00.123456+00:00"), true));
        assert!(!keep_unsent_settings(edited, Some("2026-01-02T13:00:00.123456+00:00"), true));
        assert!(keep_unsent_settings(edited, None, true));
        assert!(keep_unsent_settings(edited, Some("not a time"), true));
        assert!(keep_unsent_settings(None, None, true));
        assert!(!keep_unsent_settings(None, Some("2026-01-02T13:00:00Z"), true));
        assert!(keep_unsent_settings(None, Some("2026-01-02T13:00:00Z"), false));
        assert!(keep_unsent_settings(edited, Some("2026-01-02T13:00:00Z"), false));
        assert_eq!(pending_settings_edited_at(Some("1234:-99")), Some(1234));
        assert_eq!(pending_settings_edited_at(None), None);
    }

    #[test]
    fn each_setting_keeps_the_side_that_changed_it() {
        let base = json!({"theme": {"name": "a", "amoled": false}, "layout": "x", "old": 1});
        let local = json!({"theme": {"name": "b", "amoled": false}, "layout": "x", "old": 1});
        let remote = json!({"theme": {"name": "a", "amoled": true}, "layout": "y", "new": 2});
        assert_eq!(
            merge_settings(&base, &local, &remote, false),
            json!({"theme": {"name": "b", "amoled": true}, "layout": "y", "new": 2})
        );

        let base = json!({"layout": "x"});
        let local = json!({"layout": "mine"});
        let remote = json!({"layout": "theirs"});
        assert_eq!(merge_settings(&base, &local, &remote, true), local);
        assert_eq!(merge_settings(&base, &local, &remote, false), remote);
        assert_eq!(reconcile_settings(None, &local, &remote, true), remote);
    }

    fn group(text: &str) -> Value {
        json!({ "payload": text })
    }

    fn parsed(value: &Value) -> Value {
        serde_json::from_str(value["payload"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn options_saved_together_as_text_are_merged_one_by_one() {
        let base = group(r#"{"visible":true,"style":"wide","sort":"a"}"#);
        let local = group(r#"{"visible":false,"style":"wide","sort":"mine"}"#);
        let remote = group(r#"{"visible":true,"style":"poster","sort":"theirs"}"#);
        assert_eq!(
            parsed(&merge_settings(&base, &local, &remote, true)),
            json!({"visible": false, "style": "poster", "sort": "mine"})
        );
        assert_eq!(
            parsed(&merge_settings(&base, &local, &remote, false)),
            json!({"visible": false, "style": "poster", "sort": "theirs"})
        );
        // Text that is not a group of options is one setting.
        let base = group("");
        let local = group(r#"{"sort":"mine"}"#);
        let remote = group(r#"{"sort":"theirs"}"#);
        assert_eq!(merge_settings(&base, &local, &remote, true), local);
        assert_eq!(merge_settings(&base, &local, &remote, false), remote);
    }

    fn credentials(values: &[(&str, &'static str, &str)]) -> ProviderCredentialSnapshot {
        ProviderCredentialSnapshot {
            profile_id: 2,
            values: values
                .iter()
                .map(|(provider, field, value)| ProviderCredentialValue {
                    provider: provider.to_string(),
                    field: *field,
                    value: value.to_string(),
                })
                .collect(),
        }
    }

    fn row(provider: &str, json: Value) -> SupabaseProviderCredential {
        SupabaseProviderCredential { provider: provider.to_string(), credential_json: map(json) }
    }

    fn values(snapshot: &ProviderCredentialSnapshot) -> Vec<&str> {
        snapshot.values.iter().map(|v| v.value.as_str()).collect()
    }

    #[test]
    fn remote_credentials_replace_the_cached_ones() {
        let local = credentials(&[("debrid:torbox", "api_key", "local-torbox"), ("animeskip", "client_id", "local-anime")]);
        let rows = [
            row("DEBRID:TORBOX", json!({"api_key": "remote"})),
            row("animeskip", json!({"client_id": "remote"})),
            row("unsupported", json!({"api_key": "ignored"})),
        ];
        assert_eq!(values(&local.merge_remote(&rows, false).unwrap()), ["remote", "remote"]);
        assert_eq!(values(&local.merge_remote(&rows[..1], false).unwrap()), ["remote", ""]);
        assert_eq!(values(&local.merge_remote(&[], false).unwrap()), ["", ""]);
        // A blank remote value is a clear tombstone.
        let cleared = [row("debrid:torbox", json!({"api_key": ""}))];
        assert_eq!(values(&local.merge_remote(&cleared, true).unwrap()), ["", "local-anime"]);
        // Desktop keeps saved keys when the cloud has no row at all.
        assert_eq!(local.merge_remote(&[], true).unwrap(), local);
    }
}

/// Ports of SyncManagerTest, ProfileSettingsUploadTest, the snapshot cases of
/// ProviderCredentialModelsTest and the pending-key cases of DesktopIntegrationPreferencesTest.
/// Every request goes to a FakeServer on this machine.
#[cfg(test)]
mod manager_tests {
    use std::sync::OnceLock;

    use tokio::sync::oneshot;

    use super::*;
    use crate::app::App;
    use crate::core::storage::Store;
    use crate::testing::{FakeServer, Recorded};

    /// Signed in, without `register_all`: no observer runs, so only the test causes requests.
    fn signed_in_app(url: &str) -> Arc<App> {
        let app = App::new(Core::for_tests(Some(url)));
        app.account.auth_repository.state.set(AuthState::Authenticated {
            user_id: "user-1".to_string(),
            email: Some("user@example.test".to_string()),
            is_anonymous: false,
            session_pending: false,
        });
        app
    }

    /// An account with nothing saved.
    fn empty_account(request: &Recorded) -> (u16, Value) {
        if request.path.ends_with("_delta_cursor") {
            (200, json!(0))
        } else {
            (200, json!([]))
        }
    }

    fn paths(server: &FakeServer) -> Vec<String> {
        server.requests().into_iter().map(|request| request.path).collect()
    }

    #[tokio::test]
    async fn an_unreadable_settings_download_is_a_failure_and_not_an_empty_account() {
        for answer in [Value::Null, json!({}), json!(["x"]), json!([{ "settings_json": "{}" }])] {
            let reply = answer.clone();
            let server = FakeServer::start(move |_: &Recorded| (200, reply.clone())).await;
            let app = signed_in_app(&server.url);
            let sync = &app.account.profile_settings_sync;
            assert!(sync.fetch_platform_settings_row(1, "desktop").await.is_err(), "settings: {answer}");
            assert!(!sync.seed_profile_from(3, 2).await);
            assert!(paths(&server).iter().all(|path| !path.contains("sync_push")), "{answer}");
        }
    }

    #[tokio::test]
    async fn an_unreadable_media_server_download_is_a_failure_and_not_an_empty_account() {
        for answer in [Value::Null, json!({}), json!(["x"])] {
            let reply = answer.clone();
            let server = FakeServer::start(move |_: &Recorded| (200, reply.clone())).await;
            let app = signed_in_app(&server.url);
            assert!(app.account.media_server_sync.pull(1).await.is_err(), "{answer}");
        }
    }

    /// The "last synced" record the Kotlin app left behind must compare equal to the same untouched
    /// settings, or they are taken for unsent edits and uploaded over the cloud.
    #[tokio::test]
    async fn a_record_written_by_kotlin_matches_the_same_untouched_settings() {
        let app = signed_in_app("http://127.0.0.1:1");
        let player = &app.player_settings.player_settings_storage;
        player.save_float("hold_to_speed_value", 1.1);
        player.save_float("next_episode_threshold_percent_v2", 99.0);
        player.save_int("subtitle_font_size_sp", 24);
        // Kotlin's own text: every field, in its order, with a Float written in its shortest form.
        let record = concat!(
            "user-1\n",
            r#"{"version":4,"features":{"theme_settings":{},"poster_card_style_settings_payload":"","#,
            r#""custom_poster_url_pattern":"","custom_poster_enabled_screens":"","card_depth_style_settings_payload":"","#,
            r#""player_settings":{"hold_to_speed_value":{"type":"float","value":1.1},"#,
            r#""subtitle_font_size_sp":{"type":"int","value":24},"#,
            r#""next_episode_threshold_percent_v2":{"type":"float","value":99.0}},"stream_badge_settings":{},"#,
            r#""p2p_settings":{"p2p_enabled":false,"enable_upload":true,"hide_torrent_stats":false},"#,
            r#""debrid_settings":{},"tmdb_settings":{},"mdblist_settings":{},"meta_screen_settings_payload":"","#,
            r#""collection_mobile_settings_payload":"","continue_watching_settings_payload":"","#,
            r#""trakt_settings_payload":"","trakt_comments_settings":{},"#,
            r#""notifications_settings":{"episode_release_alerts_enabled":false}}}"#,
        );
        app.metadata.tmdb_settings_storage.save_synced_settings(1, Some(record));
        let sync = &app.account.profile_settings_sync;
        let synced = sync.load_synced_signature(1, Some("user-1")).expect("a readable record");
        let local = sync.export_settings_blob();
        for key in ["hold_to_speed_value", "next_episode_threshold_percent_v2", "subtitle_font_size_sp"] {
            assert_eq!(synced["features"]["player_settings"][key], local["features"]["player_settings"][key], "{key}");
        }
        assert_eq!(synced["features"]["p2p_settings"], local["features"]["p2p_settings"]);
        assert_eq!(synced["features"]["notifications_settings"], local["features"]["notifications_settings"]);
    }

    // --- SyncManagerTest ---

    #[tokio::test]
    async fn source_prerequisites_finish_before_source_dependent_pulls() {
        let server = FakeServer::start(empty_account).await;
        let app = signed_in_app(&server.url);

        run_ordered_profile_sync(&app, 1).await;

        let paths = paths(&server);
        let first = |needle: &str| {
            paths.iter().position(|p| p.contains(needle)).unwrap_or_else(|| panic!("no {needle} in {paths:?}"))
        };
        let settings_done = paths
            .iter()
            .rposition(|p| p.contains("_profile_settings_blob"))
            .unwrap_or_else(|| panic!("no settings request in {paths:?}"));
        for needle in ["sync_pull_provider_credentials", "/addons", "/plugins", "library", "watch_progress"] {
            assert!(first(needle) > settings_done, "{needle} ran before the settings: {paths:?}");
        }
        let credentials = first("sync_pull_provider_credentials");
        assert!(first("library") > credentials, "{paths:?}");
        assert!(first("watch_progress") > credentials, "{paths:?}");
        let watch_pulls = paths.iter().filter(|p| p.ends_with("/sync_pull_watch_progress")).count();
        assert_eq!(watch_pulls, 1, "{paths:?}");
    }

    #[tokio::test]
    async fn duplicate_active_request_for_one_profile_is_coalesced() {
        let manager = SyncManager::new(Core::for_tests(None));
        let mut run_count = 0;

        manager.launch(4, ProfileSyncRequestKind::Full, || {
            run_count += 1;
            tokio::spawn(std::future::pending::<()>())
        });
        manager.launch(4, ProfileSyncRequestKind::Full, || {
            run_count += 1;
            tokio::spawn(std::future::pending::<()>())
        });

        assert_eq!(run_count, 1);
    }

    /// The first request never finishes; its receiver errors once the request is cancelled.
    async fn assert_replaced(first: (i32, ProfileSyncRequestKind), second: (i32, ProfileSyncRequestKind)) {
        let manager = SyncManager::new(Core::for_tests(None));
        let (held, cancelled) = oneshot::channel::<()>();
        let (done, completed) = oneshot::channel::<()>();

        manager.launch(first.0, first.1, move || {
            tokio::spawn(async move {
                let _held = held;
                std::future::pending::<()>().await
            })
        });
        tokio::task::yield_now().await;
        manager.launch(second.0, second.1, move || {
            tokio::spawn(async move {
                let _ = done.send(());
            })
        });

        assert!(cancelled.await.is_err());
        assert!(completed.await.is_ok());
    }

    #[tokio::test]
    async fn new_profile_replaces_stale_in_flight_request() {
        assert_replaced((1, ProfileSyncRequestKind::Full), (2, ProfileSyncRequestKind::Full)).await;
    }

    #[tokio::test]
    async fn full_request_replaces_activity_request_for_the_same_profile() {
        assert_replaced((1, ProfileSyncRequestKind::Activity), (1, ProfileSyncRequestKind::Full)).await;
    }

    async fn activity_paths(pull_library: bool, pull_watch_activity: bool) -> Vec<String> {
        let server = FakeServer::start(empty_account).await;
        let app = signed_in_app(&server.url);
        let result = run_activity_profile_sync(&app, 1, pull_library, pull_watch_activity).await;
        assert!(result.succeeded(), "{result:?}");
        paths(&server)
    }

    #[tokio::test]
    async fn activity_sync_runs_only_requested_domains() {
        let library_only = activity_paths(true, false).await;
        assert!(library_only.iter().any(|p| p.contains("library")), "{library_only:?}");
        assert!(!library_only.iter().any(|p| p.contains("watch")), "{library_only:?}");

        let watch_only = activity_paths(false, true).await;
        assert!(watch_only.iter().any(|p| p.contains("watch")), "{watch_only:?}");
        assert!(!watch_only.iter().any(|p| p.contains("library")), "{watch_only:?}");
    }

    #[tokio::test]
    async fn failed_step_is_reported_by_ordered_sync_result() {
        let server = FakeServer::start(|request: &Recorded| {
            if request.path.ends_with("/sync_pull_watch_progress") {
                (400, json!({ "message": "source refresh failed" }))
            } else {
                empty_account(request)
            }
        })
        .await;
        let app = signed_in_app(&server.url);

        let result = run_ordered_profile_sync(&app, 1).await;

        assert!(!result.succeeded());
        assert_eq!(result.failed_steps, BTreeSet::from([ProfileSyncStep::WatchSource]));
    }

    #[test]
    fn failed_profile_sync_does_not_advance_foreground_freshness() {
        let previous = ProfilePullFreshness { profile_id: Some(3), completed_at_ms: 1_000 };
        let failure = ProfileSyncResult { failed_steps: BTreeSet::from([ProfileSyncStep::WatchSource]) };

        let mut failed = previous;
        failed.record_if_successful(3, &failure);
        let mut succeeded = previous;
        succeeded.record_if_successful(3, &ProfileSyncResult::default());
        let mut never_synced = ProfilePullFreshness::default();
        never_synced.record_if_successful(3, &failure);

        assert_eq!(failed.profile_id, Some(3));
        assert_eq!(failed.completed_at_ms, 1_000);
        assert!(succeeded.completed_at_ms > 1_000);
        assert!(succeeded.is_recent(3, 60_000));
        assert!(!never_synced.is_recent(3, 60_000));
    }

    // --- ProfileSettingsUploadTest ---

    fn switch_to_profile(app: &App, index: i32) {
        let payload = json!({
            "userId": "user-1",
            "activeProfileIndex": index,
            "profiles": [{ "profile_index": 1, "name": "One" }, { "profile_index": 2, "name": "Two" }],
        });
        app.core.storage.store("nuvio_profiles").put_string("profiles", Some(&payload.to_string()));
        app.account.profile_repository.load_cached_profiles();
    }

    #[tokio::test]
    async fn switching_profiles_during_platform_upload_cannot_disable_the_original_profile() {
        let slot: Arc<OnceLock<Arc<App>>> = Arc::new(OnceLock::new());
        let switcher = slot.clone();
        let server = FakeServer::start(move |request: &Recorded| {
            // The person changes profile while the upload is still on its way.
            if request.path.ends_with("/sync_push_profile_settings_blob") {
                switch_to_profile(switcher.get().expect("app"), 2);
            }
            (200, Value::Null)
        })
        .await;
        let app = signed_in_app(&server.url);
        let _ = slot.set(app.clone());
        switch_to_profile(&app, 1);
        let tmdb_storage = &app.metadata.tmdb_settings_storage;
        tmdb_storage.save_kids_profile_settings(1, None, Some(true), None, None, None);
        tmdb_storage.save_kids_profile_settings(2, None, Some(false), None, None, None);

        assert!(app.account.profile_settings_sync.push_current_profile_to_remote_locked(1).await);

        let pushes: Vec<Recorded> = server
            .requests()
            .into_iter()
            .filter(|r| r.path.ends_with("/sync_push_profile_settings_blob"))
            .collect();
        assert_eq!(pushes.len(), 1);
        let body = pushes[0].json();
        assert_eq!(body["p_profile_id"], 1);
        assert_eq!(body["p_platform"], "desktop");
        let tmdb = body["p_settings_json"]["features"]["tmdb_settings"].as_object().expect("tmdb settings");
        assert_eq!(decode_sync_boolean(tmdb, "tmdb_enabled"), Some(true));
        assert_eq!(app.account.profile_repository.active_profile_id(), 2);
        let saved = tmdb_storage.load_synced_settings(1).expect("recorded for the uploaded profile");
        assert!(saved.starts_with("user-1\n"));
        assert!(tmdb_storage.load_synced_settings(2).is_none());
    }

    // --- ProviderCredentialModelsTest ---

    fn snapshot_with_tmdb(sync: &ProviderCredentialSync, key: &str) -> ProviderCredentialSnapshot {
        sync.build_snapshot(1, &Default::default(), key, "", &Default::default())
    }

    fn tmdb_value(snapshot: &ProviderCredentialSnapshot) -> Option<&str> {
        snapshot.values.iter().find(|v| v.provider == "tmdb").map(|v| v.value.as_str())
    }

    /// Uploads a snapshot and returns the profile and the TMDB credential the server received.
    async fn uploaded_tmdb_credential(key: &str) -> (Value, Value) {
        let server = FakeServer::start(|_: &Recorded| (200, Value::Null)).await;
        let app = signed_in_app(&server.url);
        let sync = &app.account.provider_credential_sync;
        sync.push_snapshot(&snapshot_with_tmdb(sync, key)).await.expect("upload");

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let body = requests[0].json();
        let credentials = body["p_credentials"].as_array().expect("credentials");
        let tmdb: Vec<&Value> = credentials.iter().filter(|c| c["provider"] == "tmdb").collect();
        assert_eq!(tmdb.len(), 1);
        (body["p_profile_id"].clone(), tmdb[0]["credential_json"].clone())
    }

    #[tokio::test]
    async fn tmdb_credential_snapshot_contains_the_personal_override() {
        let (profile_id, credential) = uploaded_tmdb_credential(" personal-key ").await;

        assert_eq!(profile_id, 1);
        assert_eq!(credential, json!({ "api_key": "personal-key" }));
    }

    #[tokio::test]
    async fn empty_tmdb_override_syncs_a_clear_tombstone_instead_of_the_bundled_key() {
        let (_, credential) = uploaded_tmdb_credential("").await;

        assert_eq!(credential, json!({ "api_key": "" }));
    }

    #[test]
    fn remote_tmdb_override_can_be_replaced_and_cleared() {
        let sync = ProviderCredentialSync::new(Core::for_tests(None));
        let local = snapshot_with_tmdb(&sync, "local-key");
        let remote = [SupabaseProviderCredential {
            provider: "tmdb".to_string(),
            credential_json: json!({ "api_key": "remote-key" }).as_object().cloned().expect("object"),
        }];

        let merged = local.merge_remote(&remote, false).expect("merge");
        assert_eq!(tmdb_value(&merged), Some("remote-key"));
        let cleared = merged.merge_remote(&[], false).expect("merge");
        assert_eq!(tmdb_value(&cleared), Some(""));
    }

    // --- DesktopIntegrationPreferencesTest: two profiles ---

    fn reload_integrations(app: &App) {
        app.metadata.tmdb_settings_repository.on_profile_changed();
        app.metadata.mdb_list_settings_repository.on_profile_changed();
        app.debrid.debrid_settings_repository.on_profile_changed();
        app.player_settings.player_settings_repository.on_profile_changed();
    }

    #[tokio::test]
    async fn two_configured_tmdb_profiles_keep_different_keys_and_module_choices() {
        let app = App::new(Core::for_tests(None));
        let repository = &app.metadata.tmdb_settings_repository;
        for profile in [1, 2] {
            switch_to_profile(&app, profile);
            repository.on_profile_changed();
            repository.set_api_key(&format!("profile-{profile}-key"));
            repository.set_enabled(true);
            repository.set_use_artwork(profile == 1);
            repository.set_use_credits(profile == 2);
        }
        for _ in 0..3 {
            for profile in [1, 2] {
                switch_to_profile(&app, profile);
                repository.on_profile_changed();
                let settings = repository.snapshot();
                assert!(settings.enabled);
                assert_eq!(settings.api_key, format!("profile-{profile}-key"));
                assert_eq!(settings.use_artwork, profile == 1);
                assert_eq!(settings.use_credits, profile == 2);
                let on_disk = reloaded(&app, "nuvio_tmdb_settings");
                assert!(on_disk.get_string(&format!("tmdb_pending_preferences_{profile}")).is_some());
            }
        }
    }

    #[tokio::test]
    async fn configured_and_unconfigured_profiles_keep_their_keys_and_enablement() {
        let app = App::new(Core::for_tests(None));
        let tmdb = &app.metadata.tmdb_settings_repository;
        let mdb = &app.metadata.mdb_list_settings_repository;
        let debrid = &app.debrid.debrid_settings_repository;
        let player = &app.player_settings.player_settings_repository;
        switch_to_profile(&app, 1);
        reload_integrations(&app);
        tmdb.set_api_key("tmdb-test");
        tmdb.set_enabled(true);
        tmdb.set_use_credits(false);
        mdb.set_api_key("mdb-test");
        mdb.set_enabled(true);
        mdb.set_show_on_hero(true);
        debrid.set_torbox_api_key("torbox-test");
        debrid.set_enabled(true);
        player.set_anime_skip_client_id("anime-test".to_string());
        player.set_anime_skip_enabled(true);
        player.set_intro_db_api_key("intro-test".to_string());
        player.set_intro_submit_enabled(true);
        player.set_skip_intro_enabled(true);

        for _ in 0..3 {
            switch_to_profile(&app, 2);
            // Snapshots can be asked for before the explicit reload hooks run.
            assert!(!tmdb.snapshot().enabled);
            assert_eq!(tmdb.snapshot().api_key, "");
            assert!(!mdb.snapshot().enabled);
            assert_eq!(mdb.snapshot().api_key, "");
            assert!(!debrid.snapshot().enabled);
            player.ensure_loaded();
            assert!(!player.ui_state.value().anime_skip_enabled);
            assert_eq!(player.ui_state.value().intro_db_api_key, "");

            switch_to_profile(&app, 1);
            reload_integrations(&app);
            assert!(tmdb.snapshot().enabled);
            assert_eq!(tmdb.snapshot().api_key, "tmdb-test");
            assert!(!tmdb.snapshot().use_credits);
            assert!(mdb.snapshot().enabled);
            assert_eq!(mdb.snapshot().api_key, "mdb-test");
            assert!(mdb.snapshot().show_on_hero);
            assert!(debrid.snapshot().enabled);
            assert_eq!(debrid.snapshot().torbox_api_key(), "torbox-test");
            let settings = player.ui_state.value();
            assert!(settings.anime_skip_enabled);
            assert_eq!(settings.anime_skip_client_id, "anime-test");
            assert!(settings.intro_submit_enabled);
            assert_eq!(settings.intro_db_api_key, "intro-test");
            assert!(settings.skip_intro_enabled);
        }
    }

    // --- DesktopIntegrationPreferencesTest: unsent keys ---

    /// A second reader of the same file stands for the next start of the app.
    fn reloaded(app: &App, store: &str) -> Store {
        Store::new(app.core.storage.root_dir().join(format!("{store}.properties")))
    }

    #[tokio::test]
    async fn pending_tmdb_key_survives_reload_and_only_matching_acknowledgement_clears_it() {
        let app = App::new(Core::for_tests(None));
        let repository = &app.metadata.tmdb_settings_repository;
        let storage = &app.metadata.tmdb_settings_storage;
        let on_disk = || reloaded(&app, "nuvio_tmdb_settings").get_string("tmdb_pending_api_key_1");

        repository.set_api_key("first-key");
        assert_eq!(on_disk().as_deref(), Some("first-key"));
        repository.set_api_key("second-key");
        storage.clear_pending_api_key(1, "first-key");
        assert_eq!(storage.load_pending_api_key(1).as_deref(), Some("second-key"));
        storage.clear_pending_api_key(1, "second-key");
        assert_eq!(storage.load_pending_api_key(1), None);
        repository.set_api_key("");
        assert_eq!(on_disk().as_deref(), Some(""));
        repository.set_api_key_from_sync("remote-key");
        assert_eq!(storage.load_pending_api_key(1).as_deref(), Some(""));
    }

    #[tokio::test]
    async fn provider_key_edits_survive_reload_and_stale_acknowledgements() {
        let app = App::new(Core::for_tests(None));
        let mdb_list = &app.metadata.mdb_list_settings_repository;
        let debrid = &app.debrid.debrid_settings_repository;
        let player = &app.player_settings.player_settings_repository;
        let sync = &app.account.provider_credential_sync;

        mdb_list.set_api_key("mdb-key");
        debrid.set_provider_api_key("torbox", "torbox-key");
        debrid.set_provider_api_key("premiumize", "premiumize-key");
        debrid.set_provider_api_key("realdebrid", "real-key");
        player.set_anime_skip_client_id("anime-key".to_string());
        player.set_intro_db_api_key("intro-key".to_string());

        let saved = reloaded(&app, PENDING_PROVIDER_CREDENTIALS_STORE);
        for (provider, value) in [
            ("mdblist", "mdb-key"),
            ("debrid:torbox", "torbox-key"),
            ("debrid:premiumize", "premiumize-key"),
            ("debrid:realdebrid", "real-key"),
            ("animeskip", "anime-key"),
            ("introdb", "intro-key"),
        ] {
            let pending = saved.get_string(&pending_credential_key(1, provider));
            assert_eq!(pending.as_deref(), Some(value), "{provider}");
        }

        mdb_list.set_api_key("new-mdb-key");
        sync.pending_clear_if_matches(1, "mdblist", "mdb-key");
        assert_eq!(sync.pending_get(1, "mdblist").as_deref(), Some("new-mdb-key"));
        mdb_list.set_api_key("");
        let pending = reloaded(&app, PENDING_PROVIDER_CREDENTIALS_STORE)
            .get_string(&pending_credential_key(1, "mdblist"));
        assert_eq!(pending.as_deref(), Some(""));
    }
}

/// Ports of OfflineSyncRetryTest: changes made while the account cannot be reached must be sent
/// later and must not be undone. "Offline" is the fake server refusing the upload.
#[cfg(test)]
mod offline_retry_tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::app::App;
    use crate::library::library_models::blank_library_item;
    use crate::player_runtime::PlayerPlaybackSnapshot;
    use crate::testing::{FakeServer, Recorded};
    use crate::tracking::TrackingRefreshIntent;
    use crate::watch::{WatchProgressPlaybackSession, WatchedItem};

    const USER: &str = "offline-sync-user";

    /// Signed in with loaded profiles and no observers, so only the test causes requests.
    fn signed_in_app(url: &str) -> Arc<App> {
        let app = App::new(Core::for_tests(Some(url)));
        app.account.auth_repository.state.set(AuthState::Authenticated {
            user_id: USER.to_string(),
            email: None,
            is_anonymous: false,
            session_pending: false,
        });
        app.account.profile_repository.ensure_loaded(USER);
        app.account.profile_repository.state.modify(|state| state.is_loaded = true);
        app
    }

    /// Calls to `rpc` are refused until `online`; accepted bodies are collected.
    async fn server(
        rpc: &'static str,
        online: Arc<AtomicBool>,
        accepted: Arc<parking_lot::Mutex<Vec<String>>>,
        pulled: Value,
        pull_rpc: &'static str,
    ) -> FakeServer {
        FakeServer::start(move |request: &Recorded| {
            let body = String::from_utf8_lossy(&request.body).to_string();
            if request.path.ends_with(rpc) {
                if !online.load(Ordering::SeqCst) {
                    return (500, json!({ "message": "offline" }));
                }
                accepted.lock().push(body);
                (200, json!([]))
            } else if request.path.ends_with("_delta_cursor") {
                (200, json!(0))
            } else if request.path.ends_with(pull_rpc) {
                (200, pulled.clone())
            } else {
                (200, json!([]))
            }
        })
        .await
    }

    fn bodies(server: &FakeServer, rpc: &str) -> Vec<String> {
        server
            .requests()
            .into_iter()
            .filter(|r| r.path.ends_with(rpc))
            .map(|r| String::from_utf8_lossy(&r.body).to_string())
            .collect()
    }

    async fn wait_for(what: &str, done: impl Fn() -> bool) {
        for _ in 0..250 {
            if done() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("timed out waiting for {what}");
    }

    #[tokio::test]
    async fn watched_unmark_survives_a_failed_delete_and_server_titles_stay_local() {
        let online = Arc::new(AtomicBool::new(false));
        let accepted = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let pulled = json!([{ "content_id": "tt-offline-watched", "content_type": "movie", "title": "Movie", "watched_at": 1 }]);
        let server = server("/sync_delete_watched_items", online.clone(), accepted.clone(), pulled, "/sync_pull_watched_items").await;
        let app = signed_in_app(&server.url);
        let repo = &app.watch.watched_repository;
        let movie = WatchedItem {
            id: "tt-offline-watched".to_string(),
            r#type: "movie".to_string(),
            name: "Movie".to_string(),
            poster: None,
            release_info: None,
            season: None,
            episode: None,
            video_id: None,
            tracking_provider_id: None,
            tracking_provider_item_id: None,
            tracking_source_url: None,
            marked_at_epoch_ms: 1,
        };

        repo.mark_watched_locally(vec![movie.clone(), WatchedItem { id: "srv1:private".to_string(), ..movie.clone() }]);
        let marked: Vec<i64> = repo
            .ui_state
            .value()
            .items
            .iter()
            .filter(|i| i.id == movie.id || i.id == "srv1:private")
            .map(|i| i.marked_at_epoch_ms)
            .collect();
        assert_eq!(marked, vec![1, 1]);
        repo.push_pending_to_cloud(1, USER).await;
        let pushed = bodies(&server, "/sync_push_watched_items").join("\n");
        assert!(!pushed.contains("srv1:private"), "{pushed}");
        assert!(pushed.contains(&movie.id), "{pushed}");

        repo.unmark_watched(movie.clone());
        wait_for("the refused delete", || !bodies(&server, "/sync_delete_watched_items").is_empty()).await;
        repo.force_snapshot_refresh_from_server(1).await;
        assert!(!bodies(&server, "/sync_pull_watched_items").is_empty());
        assert!(!repo.is_watched(&movie.id, &movie.r#type, None, None));

        online.store(true, Ordering::SeqCst);
        repo.push_pending_to_cloud(1, USER).await;
        assert!(accepted.lock().iter().any(|body| body.contains(&movie.id)));
    }

    #[tokio::test]
    async fn progress_removal_survives_a_failed_delete_and_server_titles_stay_local() {
        const ID: &str = "tt-offline-progress";
        let online = Arc::new(AtomicBool::new(false));
        let accepted = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let pulled = json!([{
            "content_id": ID, "content_type": "movie", "video_id": ID,
            "position": 600_000, "duration": 6_000_000, "last_watched": 1
        }]);
        let server = server("/sync_delete_watch_progress", online.clone(), accepted.clone(), pulled, "/sync_pull_watch_progress").await;
        let app = signed_in_app(&server.url);
        let repo = &app.watch.watch_progress_repository;

        for content_id in [ID, "srv1:private"] {
            let session: WatchProgressPlaybackSession = serde_json::from_value(json!({
                "profileId": 1, "contentType": "movie", "parentMetaId": content_id,
                "parentMetaType": "movie", "videoId": content_id, "title": "Movie"
            }))
            .expect("session");
            let snapshot = PlayerPlaybackSnapshot { position_ms: 600_000, duration_ms: 6_000_000, ..Default::default() };
            repo.upsert_playback_progress(&session, &snapshot, false);
        }
        repo.push_pending_to_cloud(1, USER).await;
        let pushed = bodies(&server, "/sync_push_watch_progress").join("\n");
        assert!(!pushed.contains("srv1:private"), "{pushed}");
        assert!(pushed.contains(ID), "{pushed}");

        repo.remove_progress(ID, None, None);
        wait_for("the refused delete", || !bodies(&server, "/sync_delete_watch_progress").is_empty()).await;
        repo.force_snapshot_refresh_from_server(1).await;
        assert!(!bodies(&server, "/sync_pull_watch_progress").is_empty());
        assert!(!repo.ui_state.value().entries.iter().any(|e| e.parent_meta_id == ID));

        online.store(true, Ordering::SeqCst);
        repo.push_pending_to_cloud(1, USER).await;
        assert!(accepted.lock().iter().any(|body| body.contains(ID)));
    }

    #[tokio::test]
    async fn a_library_save_that_failed_to_upload_is_sent_after_the_next_pull() {
        let online = Arc::new(AtomicBool::new(false));
        let accepted = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let server = server("/sync_push_library_items", online.clone(), accepted.clone(), json!([]), "/sync_pull_library").await;
        let app = signed_in_app(&server.url);
        let repo = &app.library.library_repository;

        repo.save(blank_library_item("tt-offline-library", "movie", "Movie", 1));
        wait_for("the refused upload", || !bodies(&server, "/sync_push_library_items").is_empty()).await;

        online.store(true, Ordering::SeqCst);
        repo.pull_from_server(1, TrackingRefreshIntent::Automatic).await;
        wait_for("the retried upload", || accepted.lock().iter().any(|body| body.contains("tt-offline-library"))).await;
    }

    #[tokio::test]
    async fn a_collection_edit_is_marked_unsent_until_uploaded() {
        let app = signed_in_app("http://127.0.0.1:9");
        let collections = &app.home.collection_repository;
        collections.storage.save_unsent(false);
        collections.add_collection(
            serde_json::from_value(json!({ "id": "offline-collection", "title": "Offline" })).expect("collection"),
        );
        assert!(collections.storage.load_unsent());
    }
}

/// Ports of KidsTmdbSettingsPolicyTest, except the cases of the old shared-bucket migration, which
/// has no Rust counterpart (that bucket belongs to the parent fork's server).
#[cfg(test)]
mod kids_tmdb_policy_tests {
    use super::*;

    /// Kotlin `withKidsTmdbEnrichment`: merge the given choices into the blob.
    fn with_enrichment(
        blob: &Value,
        enabled: bool,
        use_credits: Option<bool>,
        use_productions: Option<bool>,
        use_networks: Option<bool>,
    ) -> Value {
        let given = [
            ("tmdb_enabled", Some(enabled)),
            ("tmdb_use_credits", use_credits),
            ("tmdb_use_productions", use_productions),
            ("tmdb_use_networks", use_networks),
        ];
        let choices: Map<String, Value> = given
            .into_iter()
            .filter_map(|(key, value)| value.map(|v| (key.to_string(), encode_sync_boolean(v))))
            .collect();
        with_shared_tmdb_settings(blob, &choices)
    }

    fn enriched(enabled: bool, use_credits: Option<bool>) -> Value {
        with_enrichment(&json!({}), enabled, use_credits, None, None)
    }

    fn preference(local: Option<bool>, blob: &Value, key: &str, default: bool) -> bool {
        kids_tmdb_preference(local, &tmdb_settings_from_profile_blob(blob), key, default)
    }

    #[test]
    fn production_defaults_override_copied_settings_and_preserve_later_opt_ins() {
        let copied = with_enrichment(&json!({}), true, None, Some(true), Some(true));
        let child = with_enrichment(&copied, true, None, Some(false), Some(false));
        for key in ["tmdb_use_productions", "tmdb_use_networks"] {
            assert!(!preference(None, &child, key, false));
            assert!(!preference(Some(false), &copied, key, false));
            assert!(preference(Some(true), &child, key, false));
            assert!(!preference(None, &json!({}), key, false));
        }
        let opted_in: Map<String, Value> = ["tmdb_use_productions", "tmdb_use_networks"]
            .into_iter()
            .map(|key| (key.to_string(), encode_sync_boolean(true)))
            .collect();
        let mut shared = tmdb_settings_from_profile_blob(&child);
        shared.extend(opted_in);
        let on_another_device = with_shared_tmdb_settings(&child, &shared);
        assert!(preference(None, &on_another_device, "tmdb_use_productions", false));
        assert!(preference(None, &on_another_device, "tmdb_use_networks", false));
        let edited = with_enrichment(&on_another_device, true, None, None, None);
        assert!(preference(None, &edited, "tmdb_use_productions", false));
        assert!(preference(None, &edited, "tmdb_use_networks", false));
    }

    #[test]
    fn setup_enables_enrichment_without_replacing_other_preferences_or_uploading_keys() {
        let original = json!({
            "version": 4,
            "futureRoot": "keep",
            "features": {
                "player_settings": { "keep": "player" },
                "futureFeature": "keep",
                "tmdb_settings": {
                    "tmdb_enabled": encode_sync_boolean(false),
                    "tmdb_api_key": encode_sync_string("must-not-upload"),
                    "tmdb_language": encode_sync_string("fr"),
                    "tmdb_use_trailers": encode_sync_boolean(false),
                    "tmdb_use_credits": encode_sync_boolean(true),
                }
            }
        });
        let updated = with_enrichment(&original, true, Some(false), None, None);
        let tmdb = updated["features"]["tmdb_settings"].as_object().expect("tmdb");
        assert_eq!(decode_sync_boolean(tmdb, "tmdb_enabled"), Some(true));
        assert_eq!(decode_sync_boolean(tmdb, "tmdb_use_credits"), Some(false));
        assert_eq!(decode_sync_boolean(tmdb, "tmdb_use_trailers"), Some(false));
        assert_eq!(decode_sync_string(tmdb, "tmdb_language").as_deref(), Some("fr"));
        assert!(!tmdb.contains_key("tmdb_api_key"));
        assert_eq!(updated["futureRoot"], original["futureRoot"]);
        assert_eq!(updated["features"]["player_settings"], original["features"]["player_settings"]);
        assert_eq!(updated["features"]["futureFeature"], original["features"]["futureFeature"]);
    }

    #[test]
    fn cast_default_overrides_the_copied_setting_and_later_edits_preserve_the_choice() {
        let copied = enriched(true, Some(true));
        let child = with_enrichment(&copied, true, Some(false), None, None);
        assert!(!preference(None, &child, "tmdb_use_credits", true));
        assert!(!preference(Some(false), &copied, "tmdb_use_credits", true));
        assert!(preference(Some(true), &child, "tmdb_use_credits", true));
        let disabled = with_enrichment(&child, false, None, None, None);
        let tmdb = tmdb_settings_from_profile_blob(&disabled);
        assert_eq!(decode_sync_boolean(&tmdb, "tmdb_use_credits"), Some(false));
        assert!(preference(None, &json!({}), "tmdb_use_credits", true));
    }

    #[test]
    fn later_key_changes_preserve_the_local_opt_out_and_fresh_devices_respect_synced_opt_out() {
        let remote_enabled = enriched(true, None);
        let remote_disabled = enriched(false, None);
        assert!(!preference(Some(false), &remote_enabled, "tmdb_enabled", true));
        assert!(!preference(None, &remote_disabled, "tmdb_enabled", true));
        assert!(preference(Some(true), &remote_disabled, "tmdb_enabled", true));
        assert!(preference(None, &json!({}), "tmdb_enabled", true));
    }

    #[test]
    fn shared_preferences_carry_no_keys_and_preserve_platform_specific_settings() {
        let platform = json!({
            "version": 4,
            "features": {
                "player_settings": { "keep": "player" },
                "theme_settings": { "keep": "theme" },
                "tmdb_settings": {
                    "tmdb_enabled": encode_sync_boolean(false),
                    "tmdb_api_key": encode_sync_string("local-secret"),
                    "tmdb_language": encode_sync_string("de"),
                    "tmdb_use_trailers": encode_sync_boolean(false),
                    "tmdb_use_credits": encode_sync_boolean(true),
                }
            }
        });
        let shared = tmdb_settings_with_preferences(
            tmdb_settings_from_profile_blob(&platform),
            [
                ("tmdb_enabled", true),
                ("tmdb_use_credits", false),
                ("tmdb_use_productions", false),
                ("tmdb_use_networks", false),
            ],
        );
        let text = Value::Object(shared.clone()).to_string();
        assert!(!text.contains("local-secret"));
        assert!(!text.contains("tmdb_api_key"));
        let merged = with_shared_tmdb_settings(&platform, &shared);
        let tmdb = merged["features"]["tmdb_settings"].as_object().expect("tmdb");
        assert_eq!(decode_sync_boolean(tmdb, "tmdb_enabled"), Some(true));
        assert_eq!(decode_sync_boolean(tmdb, "tmdb_use_credits"), Some(false));
        assert_eq!(decode_sync_string(tmdb, "tmdb_language").as_deref(), Some("de"));
        assert_eq!(decode_sync_boolean(tmdb, "tmdb_use_trailers"), Some(false));
        assert!(!tmdb.contains_key("tmdb_api_key"));
        assert_eq!(merged["features"]["player_settings"], platform["features"]["player_settings"]);
        assert_eq!(merged["features"]["theme_settings"], platform["features"]["theme_settings"]);
        assert_eq!(merged["version"], platform["version"]);
    }
}
