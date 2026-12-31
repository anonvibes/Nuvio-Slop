//! Port of DebridSettingsRepository.kt + DebridSettingsStorage(.desktop).kt.
use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::account::{decode_sync_boolean, decode_sync_int, decode_sync_string, encode_sync_boolean, encode_sync_int, encode_sync_string};
use crate::core::storage::{profile_key, Store};
use crate::core::{Core, StateFlow};
use super::*;

const ENABLED_KEY: &str = "debrid_enabled";
const CLOUD_LIBRARY_ENABLED_KEY: &str = "debrid_cloud_library_enabled";
const PREFERRED_RESOLVER_PROVIDER_ID_KEY: &str = "debrid_preferred_resolver_provider_id";
const TORBOX_API_KEY_KEY: &str = "debrid_torbox_api_key";
const REAL_DEBRID_API_KEY_KEY: &str = "debrid_real_debrid_api_key";
const INSTANT_PLAYBACK_PREPARATION_LIMIT_KEY: &str = "debrid_instant_playback_preparation_limit";
const STREAM_MAX_RESULTS_KEY: &str = "debrid_stream_max_results";
const STREAM_SORT_MODE_KEY: &str = "debrid_stream_sort_mode";
const STREAM_MINIMUM_QUALITY_KEY: &str = "debrid_stream_minimum_quality";
const STREAM_DOLBY_VISION_FILTER_KEY: &str = "debrid_stream_dolby_vision_filter";
const STREAM_HDR_FILTER_KEY: &str = "debrid_stream_hdr_filter";
const STREAM_CODEC_FILTER_KEY: &str = "debrid_stream_codec_filter";
const STREAM_PREFERENCES_KEY: &str = "debrid_stream_preferences";
const STREAM_NAME_TEMPLATE_KEY: &str = "debrid_stream_name_template";
const STREAM_DESCRIPTION_TEMPLATE_KEY: &str = "debrid_stream_description_template";
const PENDING_DEVICE_AUTHORIZATION_PREFIX: &str = "debrid_pending_device_authorization_";

fn normalized_provider_key_part(provider_id: &str) -> String {
    DebridProviders::by_id(Some(provider_id)).map(|p| p.id).unwrap_or_else(|| {
        let lower = provider_id.trim().to_lowercase();
        match regex::Regex::new("[^a-z0-9_]+") {
            Ok(re) => re.replace_all(&lower, "_").into_owned(),
            Err(_) => lower,
        }
    })
}

fn provider_api_key_key(provider_id: &str) -> String {
    let normalized = normalized_provider_key_part(provider_id);
    match normalized.as_str() {
        DebridProviders::TORBOX_ID => TORBOX_API_KEY_KEY.to_string(),
        DebridProviders::REAL_DEBRID_ID => REAL_DEBRID_API_KEY_KEY.to_string(),
        other => format!("debrid_{other}_api_key"),
    }
}

fn pending_device_authorization_key(provider_id: &str) -> String {
    format!("{PENDING_DEVICE_AUTHORIZATION_PREFIX}{}", normalized_provider_key_part(provider_id))
}

fn sync_keys() -> Vec<String> {
    let mut keys: Vec<String> = [
        ENABLED_KEY,
        CLOUD_LIBRARY_ENABLED_KEY,
        PREFERRED_RESOLVER_PROVIDER_ID_KEY,
        INSTANT_PLAYBACK_PREPARATION_LIMIT_KEY,
        STREAM_MAX_RESULTS_KEY,
        STREAM_SORT_MODE_KEY,
        STREAM_MINIMUM_QUALITY_KEY,
        STREAM_DOLBY_VISION_FILTER_KEY,
        STREAM_HDR_FILTER_KEY,
        STREAM_CODEC_FILTER_KEY,
        STREAM_PREFERENCES_KEY,
        STREAM_NAME_TEMPLATE_KEY,
        STREAM_DESCRIPTION_TEMPLATE_KEY,
    ]
    .iter()
    .map(|k| k.to_string())
    .collect();
    keys.extend(DebridProviders::all().iter().map(|p| provider_api_key_key(&p.id)));
    keys
}

const STRING_KEYS: [&str; 8] = [
    STREAM_SORT_MODE_KEY,
    STREAM_MINIMUM_QUALITY_KEY,
    STREAM_DOLBY_VISION_FILTER_KEY,
    STREAM_HDR_FILTER_KEY,
    STREAM_CODEC_FILTER_KEY,
    STREAM_PREFERENCES_KEY,
    STREAM_NAME_TEMPLATE_KEY,
    STREAM_DESCRIPTION_TEMPLATE_KEY,
];

/// Kotlin `object DebridSettingsStorage` (desktop store). Credentials, preferences and pending
/// sign-ins belong to the selected profile.
pub struct DebridSettingsStorage { core: Arc<Core> }
impl DebridSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    fn store(&self) -> Arc<Store> { self.core.storage.store("nuvio_debrid_settings") }
    fn profile_id(&self) -> i32 { self.core.app().account.profile_repository.active_profile_id() }
    fn scoped(&self, key: &str) -> String { profile_key(key, self.profile_id()) }

    fn load_string(&self, key: &str) -> Option<String> { self.store().get_string(&self.scoped(key)) }
    fn save_string(&self, key: &str, value: &str) { self.store().put_string(&self.scoped(key), Some(value)) }
    fn load_boolean(&self, key: &str) -> Option<bool> { self.store().get_boolean(&self.scoped(key)) }
    fn save_boolean(&self, key: &str, value: bool) { self.store().put_boolean(&self.scoped(key), value) }
    fn load_int(&self, key: &str) -> Option<i32> { self.store().get_int(&self.scoped(key)) }
    fn save_int(&self, key: &str, value: i32) { self.store().put_int(&self.scoped(key), value) }

    pub fn load_enabled(&self) -> Option<bool> { self.load_boolean(ENABLED_KEY) }
    pub fn save_enabled(&self, enabled: bool) { self.save_boolean(ENABLED_KEY, enabled) }
    pub fn load_cloud_library_enabled(&self) -> Option<bool> { self.load_boolean(CLOUD_LIBRARY_ENABLED_KEY) }
    pub fn save_cloud_library_enabled(&self, enabled: bool) { self.save_boolean(CLOUD_LIBRARY_ENABLED_KEY, enabled) }
    pub fn load_preferred_resolver_provider_id(&self) -> Option<String> { self.load_string(PREFERRED_RESOLVER_PROVIDER_ID_KEY) }
    pub fn save_preferred_resolver_provider_id(&self, provider_id: &str) { self.save_string(PREFERRED_RESOLVER_PROVIDER_ID_KEY, provider_id) }
    pub fn load_provider_api_key(&self, provider_id: &str) -> Option<String> { self.load_string(&provider_api_key_key(provider_id)) }
    pub fn save_provider_api_key(&self, provider_id: &str, api_key: &str) { self.save_string(&provider_api_key_key(provider_id), api_key) }
    pub fn load_instant_playback_preparation_limit(&self) -> Option<i32> { self.load_int(INSTANT_PLAYBACK_PREPARATION_LIMIT_KEY) }
    pub fn save_instant_playback_preparation_limit(&self, limit: i32) { self.save_int(INSTANT_PLAYBACK_PREPARATION_LIMIT_KEY, limit) }
    pub fn load_stream_max_results(&self) -> Option<i32> { self.load_int(STREAM_MAX_RESULTS_KEY) }
    pub fn save_stream_max_results(&self, max_results: i32) { self.save_int(STREAM_MAX_RESULTS_KEY, max_results) }
    pub fn load_stream_sort_mode(&self) -> Option<String> { self.load_string(STREAM_SORT_MODE_KEY) }
    pub fn save_stream_sort_mode(&self, mode: &str) { self.save_string(STREAM_SORT_MODE_KEY, mode) }
    pub fn load_stream_minimum_quality(&self) -> Option<String> { self.load_string(STREAM_MINIMUM_QUALITY_KEY) }
    pub fn save_stream_minimum_quality(&self, quality: &str) { self.save_string(STREAM_MINIMUM_QUALITY_KEY, quality) }
    pub fn load_stream_dolby_vision_filter(&self) -> Option<String> { self.load_string(STREAM_DOLBY_VISION_FILTER_KEY) }
    pub fn save_stream_dolby_vision_filter(&self, filter: &str) { self.save_string(STREAM_DOLBY_VISION_FILTER_KEY, filter) }
    pub fn load_stream_hdr_filter(&self) -> Option<String> { self.load_string(STREAM_HDR_FILTER_KEY) }
    pub fn save_stream_hdr_filter(&self, filter: &str) { self.save_string(STREAM_HDR_FILTER_KEY, filter) }
    pub fn load_stream_codec_filter(&self) -> Option<String> { self.load_string(STREAM_CODEC_FILTER_KEY) }
    pub fn save_stream_codec_filter(&self, filter: &str) { self.save_string(STREAM_CODEC_FILTER_KEY, filter) }
    pub fn load_stream_preferences(&self) -> Option<String> { self.load_string(STREAM_PREFERENCES_KEY) }
    pub fn save_stream_preferences(&self, preferences: &str) { self.save_string(STREAM_PREFERENCES_KEY, preferences) }
    pub fn load_stream_name_template(&self) -> Option<String> { self.load_string(STREAM_NAME_TEMPLATE_KEY) }
    pub fn save_stream_name_template(&self, template: &str) { self.save_string(STREAM_NAME_TEMPLATE_KEY, template) }
    pub fn load_stream_description_template(&self) -> Option<String> { self.load_string(STREAM_DESCRIPTION_TEMPLATE_KEY) }
    pub fn save_stream_description_template(&self, template: &str) { self.save_string(STREAM_DESCRIPTION_TEMPLATE_KEY, template) }
    pub fn load_pending_device_authorization(&self, provider_id: &str) -> Option<String> {
        self.load_string(&pending_device_authorization_key(provider_id))
    }
    pub fn save_pending_device_authorization(&self, provider_id: &str, payload: &str) {
        self.save_string(&pending_device_authorization_key(provider_id), payload)
    }
    pub fn clear_pending_device_authorization(&self, provider_id: &str) {
        self.store().remove(&self.scoped(&pending_device_authorization_key(provider_id)))
    }

    pub fn export_to_sync_payload(&self) -> Map<String, Value> {
        let mut payload = Map::new();
        if let Some(v) = self.load_enabled() { payload.insert(ENABLED_KEY.into(), encode_sync_boolean(v)); }
        if let Some(v) = self.load_cloud_library_enabled() { payload.insert(CLOUD_LIBRARY_ENABLED_KEY.into(), encode_sync_boolean(v)); }
        if let Some(v) = self.load_preferred_resolver_provider_id() { payload.insert(PREFERRED_RESOLVER_PROVIDER_ID_KEY.into(), encode_sync_string(&v)); }
        for provider in DebridProviders::all() {
            if let Some(v) = self.load_provider_api_key(&provider.id) { payload.insert(provider_api_key_key(&provider.id), encode_sync_string(&v)); }
        }
        if let Some(v) = self.load_instant_playback_preparation_limit() { payload.insert(INSTANT_PLAYBACK_PREPARATION_LIMIT_KEY.into(), encode_sync_int(v)); }
        if let Some(v) = self.load_stream_max_results() { payload.insert(STREAM_MAX_RESULTS_KEY.into(), encode_sync_int(v)); }
        for key in STRING_KEYS {
            if let Some(v) = self.load_string(key) { payload.insert(key.into(), encode_sync_string(&v)); }
        }
        payload
    }

    pub fn replace_from_sync_payload(&self, payload: &Map<String, Value>) {
        let profile = self.profile_id();
        let _ = self.store().update(|edit| {
            for key in sync_keys() {
                edit.remove(&profile_key(&key, profile));
            }
            if let Some(v) = decode_sync_boolean(payload, ENABLED_KEY) { edit.put_boolean(&profile_key(ENABLED_KEY, profile), v); }
            if let Some(v) = decode_sync_boolean(payload, CLOUD_LIBRARY_ENABLED_KEY) { edit.put_boolean(&profile_key(CLOUD_LIBRARY_ENABLED_KEY, profile), v); }
            if let Some(v) = decode_sync_string(payload, PREFERRED_RESOLVER_PROVIDER_ID_KEY) {
                edit.put_string(&profile_key(PREFERRED_RESOLVER_PROVIDER_ID_KEY, profile), Some(&v));
            }
            for provider in DebridProviders::all() {
                let key = provider_api_key_key(&provider.id);
                if let Some(v) = decode_sync_string(payload, &key) { edit.put_string(&profile_key(&key, profile), Some(&v)); }
            }
            for key in [INSTANT_PLAYBACK_PREPARATION_LIMIT_KEY, STREAM_MAX_RESULTS_KEY] {
                if let Some(v) = decode_sync_int(payload, key) { edit.put_int(&profile_key(key, profile), v); }
            }
            for key in STRING_KEYS {
                if let Some(v) = decode_sync_string(payload, key) { edit.put_string(&profile_key(key, profile), Some(&v)); }
            }
            Ok::<_, std::convert::Infallible>(())
        });
    }
}

#[derive(Default)]
struct Loaded {
    loaded_profile_id: Option<i32>,
    settings: DebridSettings,
}

/// Kotlin `object DebridSettingsRepository`.
pub struct DebridSettingsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<DebridSettings>,
    state: Mutex<Loaded>,
}

impl DebridSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(DebridSettings::default()), state: Mutex::new(Loaded::default()) }
    }

    fn storage(&self, app: &crate::app::App) -> DebridSettingsStorage {
        DebridSettingsStorage::new(app.core.clone())
    }

    fn active_profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }

    pub fn ensure_loaded(&self) {
        let profile = self.active_profile_id();
        let mut state = self.state.lock();
        if state.loaded_profile_id == Some(profile) {
            return;
        }
        self.load_from_disk(&mut state);
    }

    pub fn on_profile_changed(&self) {
        let mut state = self.state.lock();
        self.load_from_disk(&mut state);
    }

    pub fn clear_local_state(&self) {
        let mut state = self.state.lock();
        state.loaded_profile_id = None;
        state.settings.provider_api_keys = BTreeMap::new();
        state.settings.preferred_resolver_provider_id = String::new();
        state.settings.enabled = false;
        self.ui_state.set(DebridSettings::default());
    }

    pub fn snapshot(&self) -> DebridSettings {
        self.ensure_loaded();
        self.ui_state.value()
    }

    fn publish(&self, state: &Loaded) {
        self.ui_state.set(state.settings.clone());
    }

    fn mark_changed(&self) {
        self.core.app().account.profile_settings_sync.mark_integration_preferences_changed();
    }

    /// Kotlin `ProfileRepository.settingsGuard.withLock`: a setter never straddles a profile switch.
    fn guarded<T>(&self, edit: impl FnOnce() -> T) -> T {
        self.core.app().account.profile_repository.settings_guard.with_lock(edit)
    }

    pub fn set_enabled(&self, value: bool) {
        self.guarded(|| self.set_enabled_locked(value));
    }

    fn set_enabled_locked(&self, value: bool) {
        self.ensure_loaded();
        {
            let mut state = self.state.lock();
            if value && !has_resolver_provider(&state.settings) { return; }
            if state.settings.enabled == value { return; }
            state.settings.enabled = value;
            self.storage(&self.core.app()).save_enabled(value);
        }
        self.mark_changed();
        self.publish(&self.state.lock());
    }

    pub fn set_cloud_library_enabled(&self, value: bool) {
        self.guarded(|| self.set_cloud_library_enabled_locked(value));
    }

    fn set_cloud_library_enabled_locked(&self, value: bool) {
        self.ensure_loaded();
        {
            let mut state = self.state.lock();
            if value && !has_cloud_library_provider(&state.settings) { return; }
            if state.settings.cloud_library_enabled == value { return; }
            state.settings.cloud_library_enabled = value;
            self.storage(&self.core.app()).save_cloud_library_enabled(value);
        }
        self.mark_changed();
        self.publish(&self.state.lock());
    }

    pub fn set_provider_api_key(&self, provider_id: &str, value: &str) {
        self.guarded(|| self.set_provider_api_key_locked(provider_id, value));
    }

    fn set_provider_api_key_locked(&self, provider_id: &str, value: &str) {
        self.ensure_loaded();
        let Some(provider) = DebridProviders::by_id(Some(provider_id)) else { return };
        let normalized = value.trim().to_string();
        if self.state.lock().settings.provider_api_keys.get(&provider.id).map(String::as_str).unwrap_or("") == normalized {
            return;
        }
        self.core
            .app()
            .account
            .provider_credential_sync
            .record_local_edit(&format!("debrid:{}", provider.id), &normalized);
        let storage = self.storage(&self.core.app());
        let mut state = self.state.lock();
        if normalized.is_empty() {
            state.settings.provider_api_keys.remove(&provider.id);
        } else {
            state.settings.provider_api_keys.insert(provider.id.clone(), normalized.clone());
        }
        normalize_preferred_resolver_provider_id(&storage, &mut state.settings);
        if !has_resolver_provider(&state.settings) {
            state.settings.enabled = false;
            storage.save_enabled(false);
        }
        // A key arriving after the settings were synced turns the saved switch back on.
        state.settings.enabled = storage.load_enabled() == Some(true) && has_resolver_provider(&state.settings);
        storage.save_provider_api_key(&provider.id, &normalized);
        self.publish(&state);
    }

    pub fn set_torbox_api_key(&self, value: &str) { self.set_provider_api_key(DebridProviders::TORBOX_ID, value) }
    pub fn set_real_debrid_api_key(&self, value: &str) { self.set_provider_api_key(DebridProviders::REAL_DEBRID_ID, value) }
    pub fn set_premiumize_api_key(&self, value: &str) { self.set_provider_api_key(DebridProviders::PREMIUMIZE_ID, value) }

    pub fn set_preferred_resolver_provider_id(&self, provider_id: &str) {
        self.ensure_loaded();
        let mut state = self.state.lock();
        let normalized = DebridProviders::by_id(Some(provider_id)).map(|p| p.id).unwrap_or_default();
        let connected = connected_resolver_provider_ids(&state.settings);
        let next = connected
            .iter()
            .find(|id| **id == normalized)
            .or_else(|| connected.first())
            .cloned()
            .unwrap_or_default();
        if state.settings.preferred_resolver_provider_id == next { return; }
        state.settings.preferred_resolver_provider_id = next.clone();
        self.publish(&state);
        self.storage(&self.core.app()).save_preferred_resolver_provider_id(&next);
    }

    pub fn set_instant_playback_preparation_limit(&self, value: i32) {
        self.ensure_loaded();
        let mut state = self.state.lock();
        let normalized = normalize_debrid_instant_playback_preparation_limit(value);
        if state.settings.instant_playback_preparation_limit == normalized { return; }
        state.settings.instant_playback_preparation_limit = normalized;
        self.publish(&state);
        self.storage(&self.core.app()).save_instant_playback_preparation_limit(normalized);
    }

    pub fn set_stream_preferences(&self, value: DebridStreamPreferences) {
        self.ensure_loaded();
        let mut state = self.state.lock();
        let normalized = value.normalized();
        let next_sort_mode = legacy_mode_for_sort_criteria(&normalized.sort_criteria);
        let sort_mode_changed = state.settings.stream_sort_mode != next_sort_mode;
        if state.settings.stream_preferences == normalized && !sort_mode_changed { return; }
        state.settings.stream_max_results = normalized.max_results;
        state.settings.stream_preferences = normalized;
        state.settings.stream_sort_mode = next_sort_mode;
        self.publish(&state);
        let storage = self.storage(&self.core.app());
        storage.save_stream_max_results(state.settings.stream_max_results);
        if sort_mode_changed {
            storage.save_stream_sort_mode(&enum_name(&next_sort_mode));
        }
        storage.save_stream_preferences(&encode_stream_preferences(&state.settings.stream_preferences.normalized()));
    }

    pub fn set_stream_name_template(&self, value: &str) {
        self.ensure_loaded();
        let mut state = self.state.lock();
        let normalized = normalize_stream_template(value, DebridStreamFormatterDefaults::LEGACY_NAME_TEMPLATE);
        if state.settings.stream_name_template == normalized { return; }
        state.settings.stream_name_template = normalized.clone();
        self.publish(&state);
        self.storage(&self.core.app()).save_stream_name_template(&normalized);
    }

    pub fn set_stream_description_template(&self, value: &str) {
        self.ensure_loaded();
        let mut state = self.state.lock();
        let normalized = normalize_stream_template(value, DebridStreamFormatterDefaults::LEGACY_DESCRIPTION_TEMPLATE);
        if state.settings.stream_description_template == normalized { return; }
        state.settings.stream_description_template = normalized.clone();
        self.publish(&state);
        self.storage(&self.core.app()).save_stream_description_template(&normalized);
    }

    pub fn set_stream_templates(&self, name_template: &str, description_template: &str) {
        self.ensure_loaded();
        let mut state = self.state.lock();
        state.settings.stream_name_template =
            normalize_stream_template(name_template, DebridStreamFormatterDefaults::LEGACY_NAME_TEMPLATE);
        state.settings.stream_description_template =
            normalize_stream_template(description_template, DebridStreamFormatterDefaults::LEGACY_DESCRIPTION_TEMPLATE);
        self.publish(&state);
        let storage = self.storage(&self.core.app());
        storage.save_stream_name_template(&state.settings.stream_name_template);
        storage.save_stream_description_template(&state.settings.stream_description_template);
    }

    pub fn reset_stream_templates(&self) {
        self.set_stream_templates(DebridStreamFormatterDefaults::NAME_TEMPLATE, DebridStreamFormatterDefaults::DESCRIPTION_TEMPLATE)
    }

    fn load_from_disk(&self, state: &mut Loaded) {
        state.loaded_profile_id = Some(self.active_profile_id());
        let storage = self.storage(&self.core.app());
        let s = &mut state.settings;
        s.provider_api_keys = DebridProviders::all()
            .into_iter()
            .filter_map(|provider| {
                let key = storage.load_provider_api_key(&provider.id)?.trim().to_string();
                (!key.is_empty()).then_some((provider.id, key))
            })
            .collect();
        normalize_preferred_resolver_provider_id(&storage, s);
        s.enabled = storage.load_enabled().unwrap_or(false) && has_resolver_provider(s);
        s.cloud_library_enabled = storage.load_cloud_library_enabled().unwrap_or(true);
        s.instant_playback_preparation_limit = normalize_debrid_instant_playback_preparation_limit(
            storage.load_instant_playback_preparation_limit().unwrap_or(0),
        );
        s.stream_max_results = normalize_debrid_stream_max_results(storage.load_stream_max_results().unwrap_or(0));
        s.stream_sort_mode = enum_value_or(storage.load_stream_sort_mode(), DebridStreamSortMode::DEFAULT);
        s.stream_minimum_quality = enum_value_or(storage.load_stream_minimum_quality(), DebridStreamMinimumQuality::ANY);
        s.stream_dolby_vision_filter = enum_value_or(storage.load_stream_dolby_vision_filter(), DebridStreamFeatureFilter::ANY);
        s.stream_hdr_filter = enum_value_or(storage.load_stream_hdr_filter(), DebridStreamFeatureFilter::ANY);
        s.stream_codec_filter = enum_value_or(storage.load_stream_codec_filter(), DebridStreamCodecFilter::ANY);
        let parsed = parse_stream_preferences(storage.load_stream_preferences().as_deref());
        s.stream_preferences = match &parsed {
            Some(parsed) => parsed.without_implied_resolution_rule(),
            None => legacy_stream_preferences(s),
        };
        if parsed.is_some() {
            let mode = legacy_mode_for_sort_criteria(&s.stream_preferences.sort_criteria);
            if s.stream_sort_mode != mode {
                s.stream_sort_mode = mode;
                storage.save_stream_sort_mode(&enum_name(&mode));
            }
        }
        s.stream_name_template = normalize_stream_template(
            &storage.load_stream_name_template().unwrap_or_else(|| DebridStreamFormatterDefaults::NAME_TEMPLATE.to_string()),
            DebridStreamFormatterDefaults::LEGACY_NAME_TEMPLATE,
        );
        s.stream_description_template = normalize_stream_template(
            &storage
                .load_stream_description_template()
                .unwrap_or_else(|| DebridStreamFormatterDefaults::DESCRIPTION_TEMPLATE.to_string()),
            DebridStreamFormatterDefaults::LEGACY_DESCRIPTION_TEMPLATE,
        );
        self.publish(state);
    }
}

fn has_cloud_library_provider(settings: &DebridSettings) -> bool {
    settings.has_cloud_library_provider()
}

fn connected_resolver_provider_ids(settings: &DebridSettings) -> Vec<String> {
    DebridProviders::configured_resolver_services(settings).into_iter().map(|c| c.provider.id).collect()
}

fn has_resolver_provider(settings: &DebridSettings) -> bool {
    !connected_resolver_provider_ids(settings).is_empty()
}

// The fallback is never saved: the saved choice may belong to a key that has not arrived yet.
fn normalize_preferred_resolver_provider_id(storage: &DebridSettingsStorage, settings: &mut DebridSettings) {
    let saved = storage
        .load_preferred_resolver_provider_id()
        .and_then(|id| DebridProviders::by_id(Some(&id)))
        .map(|p| p.id);
    let connected = connected_resolver_provider_ids(settings);
    settings.preferred_resolver_provider_id = saved
        .filter(|id| connected.contains(id))
        .or_else(|| connected.first().cloned())
        .unwrap_or_default();
}

fn enum_value_or<T: DeserializeOwned>(value: Option<String>, default: T) -> T {
    value.and_then(|v| serde_json::from_value(Value::String(v)).ok()).unwrap_or(default)
}

fn enum_name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn parse_stream_preferences(value: Option<&str>) -> Option<DebridStreamPreferences> {
    let value = value.filter(|v| !v.trim().is_empty())?;
    serde_json::from_str::<DebridStreamPreferences>(value).ok().map(|p| p.normalized())
}

/// Kotlin's Json leaves out fields that hold their default value.
pub(crate) fn encode_stream_preferences(preferences: &DebridStreamPreferences) -> String {
    let defaults = serde_json::to_value(DebridStreamPreferences::default()).unwrap_or_default();
    let Ok(Value::Object(object)) = serde_json::to_value(preferences) else { return "{}".to_string() };
    let mut out = Map::new();
    for (key, mut value) in object {
        if defaults.get(&key) == Some(&value) {
            continue;
        }
        if key == "sortCriteria" {
            for criterion in value.as_array_mut().into_iter().flatten() {
                if let Value::Object(fields) = criterion {
                    let kept: Map<String, Value> = std::mem::take(fields)
                        .into_iter()
                        .filter(|(k, v)| !((k == "key" && v == "RESOLUTION") || (k == "direction" && v == "DESC")))
                        .collect();
                    *fields = kept;
                }
            }
        }
        out.insert(key, value);
    }
    Value::Object(out).to_string()
}

fn normalize_stream_template(value: &str, legacy: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == legacy {
        String::new()
    } else {
        value.to_string()
    }
}

fn distinct<T: PartialEq>(values: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut out = Vec::new();
    for value in values {
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

fn or_default<T>(value: &[T], default: Vec<T>) -> Vec<T> where T: Clone {
    if value.is_empty() { default } else { value.to_vec() }
}

impl DebridStreamPreferences {
    pub fn normalized(&self) -> DebridStreamPreferences {
        let defaults = DebridStreamPreferences::default();
        let groups = |values: &[String]| distinct(values.iter().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()));
        DebridStreamPreferences {
            max_results: normalize_debrid_stream_max_results(self.max_results),
            max_per_resolution: self.max_per_resolution.clamp(0, 100),
            max_per_quality: self.max_per_quality.clamp(0, 100),
            size_min_gb: self.size_min_gb.clamp(0, 100),
            size_max_gb: self.size_max_gb.clamp(0, 100),
            preferred_resolutions: or_default(&self.preferred_resolutions, defaults.preferred_resolutions),
            preferred_qualities: or_default(&self.preferred_qualities, defaults.preferred_qualities),
            preferred_visual_tags: or_default(&self.preferred_visual_tags, defaults.preferred_visual_tags),
            preferred_audio_tags: or_default(&self.preferred_audio_tags, defaults.preferred_audio_tags),
            preferred_audio_channels: or_default(&self.preferred_audio_channels, defaults.preferred_audio_channels),
            preferred_encodes: or_default(&self.preferred_encodes, defaults.preferred_encodes),
            required_release_groups: groups(&self.required_release_groups),
            excluded_release_groups: groups(&self.excluded_release_groups),
            ..self.clone()
        }
    }

    /// Earlier versions saved "any quality" as requiring every named resolution, which hid sources
    /// that name none.
    pub fn without_implied_resolution_rule(&self) -> DebridStreamPreferences {
        use DebridStreamResolution as R;
        let named = [R::P2160, R::P1440, R::P1080, R::P720, R::P576, R::P480, R::P360];
        let implied = named.iter().all(|r| self.required_resolutions.contains(r))
            && !self.required_resolutions.contains(&R::UNKNOWN);
        if implied {
            DebridStreamPreferences { required_resolutions: Vec::new(), ..self.clone() }
        } else {
            self.clone()
        }
    }
}

pub(crate) fn resolutions_for_minimum_quality(quality: DebridStreamMinimumQuality) -> Vec<DebridStreamResolution> {
    use DebridStreamResolution as R;
    if quality == DebridStreamMinimumQuality::ANY {
        return Vec::new();
    }
    [(R::P2160, 2160), (R::P1440, 1440), (R::P1080, 1080), (R::P720, 720), (R::P576, 576), (R::P480, 480), (R::P360, 360)]
        .into_iter()
        .filter(|(_, value)| *value >= quality.min_resolution())
        .map(|(r, _)| r)
        .collect()
}

pub(crate) fn dolby_vision_tags() -> [DebridStreamVisualTag; 3] {
    use DebridStreamVisualTag as V;
    [V::DV, V::DV_ONLY, V::HDR_DV]
}

pub(crate) fn hdr_tags() -> [DebridStreamVisualTag; 6] {
    use DebridStreamVisualTag as V;
    [V::HDR, V::HDR10, V::HDR10_PLUS, V::HLG, V::HDR_ONLY, V::HDR_DV]
}

fn legacy_stream_preferences(settings: &DebridSettings) -> DebridStreamPreferences {
    let mut preferences = DebridStreamPreferences {
        max_results: normalize_debrid_stream_max_results(settings.stream_max_results),
        sort_criteria: sort_criteria_for_legacy_mode(settings.stream_sort_mode),
        required_resolutions: resolutions_for_minimum_quality(settings.stream_minimum_quality),
        ..DebridStreamPreferences::default()
    };
    apply_visual_tag_filter(&mut preferences, settings.stream_dolby_vision_filter, &dolby_vision_tags());
    apply_visual_tag_filter(&mut preferences, settings.stream_hdr_filter, &hdr_tags());
    preferences.required_encodes = match settings.stream_codec_filter {
        DebridStreamCodecFilter::ANY => vec![],
        DebridStreamCodecFilter::H264 => vec![DebridStreamEncode::AVC],
        DebridStreamCodecFilter::HEVC => vec![DebridStreamEncode::HEVC],
        DebridStreamCodecFilter::AV1 => vec![DebridStreamEncode::AV1],
    };
    preferences.normalized()
}

fn apply_visual_tag_filter(preferences: &mut DebridStreamPreferences, filter: DebridStreamFeatureFilter, tags: &[DebridStreamVisualTag]) {
    match filter {
        DebridStreamFeatureFilter::ANY => {
            preferences.required_visual_tags.retain(|t| !tags.contains(t));
            preferences.excluded_visual_tags.retain(|t| !tags.contains(t));
        }
        DebridStreamFeatureFilter::EXCLUDE => {
            preferences.required_visual_tags.retain(|t| !tags.contains(t));
            preferences.excluded_visual_tags =
                distinct(preferences.excluded_visual_tags.iter().copied().chain(tags.iter().copied()));
        }
        DebridStreamFeatureFilter::ONLY => {
            preferences.required_visual_tags =
                distinct(preferences.required_visual_tags.iter().copied().chain(tags.iter().copied()));
            preferences.excluded_visual_tags.retain(|t| !tags.contains(t));
        }
    }
}

pub(crate) fn sort_criteria_for_legacy_mode(mode: DebridStreamSortMode) -> Vec<DebridStreamSortCriterion> {
    use DebridStreamSortDirection as D;
    use DebridStreamSortKey as K;
    let c = |key, direction| DebridStreamSortCriterion { key, direction };
    match mode {
        DebridStreamSortMode::DEFAULT => DebridStreamSortCriterion::original_order(),
        DebridStreamSortMode::QUALITY_DESC => vec![c(K::RESOLUTION, D::DESC), c(K::QUALITY, D::DESC), c(K::SIZE, D::DESC)],
        DebridStreamSortMode::SIZE_DESC => vec![c(K::SIZE, D::DESC)],
        DebridStreamSortMode::SIZE_ASC => vec![c(K::SIZE, D::ASC)],
    }
}

fn legacy_mode_for_sort_criteria(criteria: &[DebridStreamSortCriterion]) -> DebridStreamSortMode {
    use DebridStreamSortMode as M;
    if criteria == DebridStreamSortCriterion::default_order().as_slice() {
        return M::QUALITY_DESC;
    }
    [M::DEFAULT, M::QUALITY_DESC, M::SIZE_DESC, M::SIZE_ASC]
        .into_iter()
        .find(|m| sort_criteria_for_legacy_mode(*m) == criteria)
        .unwrap_or(M::DEFAULT)
}

/// DesktopDebridProfileStorageTest.kt
#[cfg(test)]
mod profile_storage_tests {
    use super::*;
    use crate::core::storage::Storage;

    #[test]
    fn provider_keys_and_pending_sign_ins_survive_restart_independently() {
        let directory = tempfile::tempdir().expect("folder");
        let open = || Storage::at(directory.path(), None).expect("storage").store("debrid");
        let keys = [
            provider_api_key_key("torbox"),
            provider_api_key_key("premiumize"),
            provider_api_key_key("realdebrid"),
            pending_device_authorization_key("torbox"),
        ];
        let store = open();
        for key in &keys {
            store.put_string(&profile_key(key, 1), Some(&format!("A-{key}")));
            store.put_string(&profile_key(key, 2), Some(&format!("B-{key}")));
        }
        let restarted = open();
        for key in &keys {
            assert_eq!(restarted.get_string(&profile_key(key, 1)), Some(format!("A-{key}")));
            assert_eq!(restarted.get_string(&profile_key(key, 2)), Some(format!("B-{key}")));
            assert_eq!(restarted.get_string(&profile_key(key, 3)), None);
            restarted.remove(&profile_key(key, 2));
        }
        let after_disconnect = open();
        for key in &keys {
            assert_eq!(after_disconnect.get_string(&profile_key(key, 1)), Some(format!("A-{key}")));
            assert_eq!(after_disconnect.get_string(&profile_key(key, 2)), None);
        }
    }
}

#[cfg(test)]
#[path = "debrid_keys_tests.rs"]
mod debrid_keys_tests;
