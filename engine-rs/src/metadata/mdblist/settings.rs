//! MdbListSettings, MdbListSettingsStorage(.desktop), MdbListSettingsRepository.
use std::sync::Arc;

use parking_lot::{Mutex, ReentrantMutex};
use serde_json::{Map, Value};

use super::auth::{MdbListAuthScope, MdbListAuthState};
use super::ratings::{MdbListMetadataService, MdbListRatingsCredential};
use crate::account::{decode_sync_boolean, decode_sync_string, encode_sync_boolean, encode_sync_string};
use crate::core::storage::{profile_key, Store};
use crate::core::{Core, StateFlow};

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
    pub(crate) fn credential(&self) -> Option<MdbListRatingsCredential> {
        let key = self.api_key.trim();
        if !key.is_empty() {
            return Some(MdbListRatingsCredential::ApiKey(key.to_string()));
        }
        self.account_scope.map(MdbListRatingsCredential::Account)
    }
    pub(crate) fn with_account(&self, state: &MdbListAuthState, profile_id: i32) -> MdbListSettings {
        let scope = Some(state.scope).filter(|s| state.is_authenticated && s.profile_id == profile_id);
        MdbListSettings { account_scope: scope, ..self.clone() }
    }
    pub fn is_provider_enabled(&self, provider_id: &str) -> bool {
        match provider_id {
            "imdb" => self.use_imdb,
            "tmdb" => self.use_tmdb,
            "tomatoes" => self.use_tomatoes,
            "metacritic" => self.use_metacritic,
            "trakt" => self.use_trakt,
            "letterboxd" => self.use_letterboxd,
            "audience" => self.use_audience,
            "mal" => self.use_mal,
            _ => false,
        }
    }
    pub fn enabled_providers_in_priority_order(&self) -> Vec<String> {
        MdbListMetadataService::PROVIDER_PRIORITY_ORDER.iter()
            .filter(|p| self.is_provider_enabled(p))
            .map(|p| p.to_string())
            .collect()
    }
}

// ---- storage ----

const STORE: &str = "nuvio_mdblist_settings";
const ENABLED: &str = "mdblist_enabled";
const API_KEY: &str = "mdblist_api_key";
const SHOW_ON_HERO: &str = "mdblist_show_on_hero";
const SYNC_KEYS: [&str; 11] = [
    ENABLED, API_KEY, "mdblist_use_imdb", "mdblist_use_tmdb", "mdblist_use_tomatoes", "mdblist_use_metacritic",
    "mdblist_use_trakt", "mdblist_use_letterboxd", "mdblist_use_audience", "mdblist_use_mal", SHOW_ON_HERO,
];

pub struct MdbListSettingsStorage {
    core: Arc<Core>,
}
impl MdbListSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    fn store(&self) -> Arc<Store> { self.core.storage.store(STORE) }
    fn scoped(&self, key: &str) -> String {
        profile_key(key, self.core.app().account.profile_repository.active_profile_id())
    }
    pub fn load_boolean(&self, key: &str) -> Option<bool> { self.store().get_boolean(&self.scoped(key)) }
    pub fn save_boolean(&self, key: &str, value: bool) { self.store().put_boolean(&self.scoped(key), value) }
    pub fn load_enabled(&self) -> Option<bool> { self.load_boolean(ENABLED) }
    pub fn save_enabled(&self, enabled: bool) { self.save_boolean(ENABLED, enabled) }
    pub fn load_api_key(&self) -> Option<String> { self.store().get_string(&self.scoped(API_KEY)) }
    pub fn save_api_key(&self, api_key: &str) { self.store().put_string(&self.scoped(API_KEY), Some(api_key)) }
    pub fn load_show_on_hero(&self) -> Option<bool> { self.load_boolean(SHOW_ON_HERO) }
    pub fn save_show_on_hero(&self, enabled: bool) { self.save_boolean(SHOW_ON_HERO, enabled) }

    pub fn export_to_sync_payload(&self) -> Value {
        let store = self.store();
        let mut out = Map::new();
        for key in SYNC_KEYS {
            let scoped = self.scoped(key);
            if key == API_KEY {
                if let Some(v) = store.get_string(&scoped) { out.insert(key.into(), encode_sync_string(&v)); }
            } else if let Some(v) = store.get_boolean(&scoped) {
                out.insert(key.into(), encode_sync_boolean(v));
            }
        }
        Value::Object(out)
    }

    pub fn replace_from_sync_payload(&self, payload: &Value) {
        let empty = Map::new();
        let object = payload.as_object().unwrap_or(&empty);
        let scoped: Vec<(&str, String)> = SYNC_KEYS.iter().map(|k| (*k, self.scoped(k))).collect();
        let _ = self.store().update(|edit| {
            scoped.iter().for_each(|(_, s)| edit.remove(s));
            for (key, s) in &scoped {
                if *key == API_KEY {
                    if let Some(v) = decode_sync_string(object, key) { edit.put_string(s, Some(&v)); }
                } else if let Some(v) = decode_sync_boolean(object, key) {
                    edit.put_boolean(s, v);
                }
            }
            Ok::<_, ()>(())
        });
    }
}

// ---- repository ----

#[derive(Default)]
struct Loaded {
    has_loaded: bool,
    profile_id: Option<i32>,
    settings: MdbListSettings,
}

pub struct MdbListSettingsRepository {
    core: Arc<Core>,
    /// Kotlin combines the saved settings with `MdbListTracker.auth.state`.
    pub ui_state: StateFlow<MdbListSettings>,
    guard: ReentrantMutex<()>,
    loaded: Mutex<Loaded>,
}
impl MdbListSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(MdbListSettings::default()), guard: ReentrantMutex::new(()), loaded: Mutex::new(Loaded::default()) }
    }
    fn active(&self) -> i32 { self.core.app().account.profile_repository.active_profile_id() }

    fn combined(&self, settings: &MdbListSettings) -> MdbListSettings {
        let app = self.core.app();
        let auth = app.metadata.mdb_list_tracker.auth.state.value();
        settings.with_account(&auth, self.active())
    }
    /// Recomputes `ui_state` from the saved settings and the account state.
    pub(crate) fn republish(&self) {
        let _guard = self.guard.lock();
        let settings = self.loaded.lock().settings.clone();
        self.ui_state.set(self.combined(&settings));
    }

    pub fn ensure_loaded(&self) {
        let _guard = self.guard.lock();
        self.core.app().metadata.mdb_list_tracker.ensure_loaded();
        let id = self.active();
        {
            let loaded = self.loaded.lock();
            if loaded.has_loaded && loaded.profile_id == Some(id) {
                return;
            }
        }
        self.load_from_disk();
    }
    pub fn on_profile_changed(&self) {
        let _guard = self.guard.lock();
        self.load_from_disk();
    }
    pub fn clear_local_state(&self) {
        let _guard = self.guard.lock();
        *self.loaded.lock() = Loaded::default();
        self.republish();
    }
    pub fn snapshot(&self) -> MdbListSettings {
        let _guard = self.guard.lock();
        self.ensure_loaded();
        let settings = self.loaded.lock().settings.clone();
        self.combined(&settings)
    }

    fn set(&self, settings: MdbListSettings) {
        self.loaded.lock().settings = settings;
        self.republish();
    }
    fn mark_changed(&self) {
        self.core.app().account.profile_settings_sync.mark_integration_preferences_changed();
    }
    fn current(&self) -> MdbListSettings {
        self.ensure_loaded();
        self.loaded.lock().settings.clone()
    }

    pub fn set_enabled(&self, value: bool) {
        let _guard = self.guard.lock();
        let current = self.current();
        if current.enabled == value {
            return;
        }
        self.core.app().metadata.mdb_list_settings_storage.save_enabled(value);
        self.mark_changed();
        self.set(MdbListSettings { enabled: value, ..current });
    }
    pub fn set_api_key(&self, value: &str) {
        let _guard = self.guard.lock();
        let current = self.current();
        let normalized = value.trim().to_string();
        if current.api_key == normalized {
            return;
        }
        let app = self.core.app();
        app.account.provider_credential_sync.record_local_edit("mdblist", &normalized);
        app.metadata.mdb_list_settings_storage.save_api_key(&normalized);
        self.set(MdbListSettings { api_key: normalized, ..current });
        app.metadata.mdb_list_metadata_service.clear_cache();
    }
    pub fn set_show_on_hero(&self, value: bool) {
        let _guard = self.guard.lock();
        let current = self.current();
        if current.show_on_hero == value {
            return;
        }
        self.core.app().metadata.mdb_list_settings_storage.save_show_on_hero(value);
        self.mark_changed();
        self.set(MdbListSettings { show_on_hero: value, ..current });
    }
    pub fn set_provider_enabled(&self, provider_id: &str, value: bool) {
        let _guard = self.guard.lock();
        let current = self.current();
        let mut updated = current.clone();
        let slot = match provider_id {
            "imdb" => &mut updated.use_imdb,
            "tmdb" => &mut updated.use_tmdb,
            "tomatoes" => &mut updated.use_tomatoes,
            "metacritic" => &mut updated.use_metacritic,
            "trakt" => &mut updated.use_trakt,
            "letterboxd" => &mut updated.use_letterboxd,
            "audience" => &mut updated.use_audience,
            "mal" => &mut updated.use_mal,
            _ => return,
        };
        *slot = value;
        if updated == current {
            return;
        }
        self.core.app().metadata.mdb_list_settings_storage.save_boolean(&format!("mdblist_use_{provider_id}"), value);
        self.mark_changed();
        self.set(updated);
    }

    fn load_from_disk(&self) {
        let app = self.core.app();
        let storage = &app.metadata.mdb_list_settings_storage;
        let on = |name: &str| storage.load_boolean(name).unwrap_or(true);
        let settings = MdbListSettings {
            enabled: storage.load_enabled().unwrap_or(false),
            api_key: storage.load_api_key().unwrap_or_default().trim().to_string(),
            use_imdb: on("mdblist_use_imdb"),
            use_tmdb: on("mdblist_use_tmdb"),
            use_tomatoes: on("mdblist_use_tomatoes"),
            use_metacritic: on("mdblist_use_metacritic"),
            use_trakt: on("mdblist_use_trakt"),
            use_letterboxd: on("mdblist_use_letterboxd"),
            use_audience: on("mdblist_use_audience"),
            use_mal: on("mdblist_use_mal"),
            show_on_hero: storage.load_show_on_hero().unwrap_or(false),
            account_scope: None,
        };
        if !settings.api_key.is_empty() {
            crate::core::log::add_secret(&settings.api_key);
        }
        {
            let mut loaded = self.loaded.lock();
            loaded.has_loaded = true;
            loaded.profile_id = Some(self.active());
        }
        self.set(settings);
    }
}
