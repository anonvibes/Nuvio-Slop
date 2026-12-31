//! TmdbSettings.kt, TmdbSettingsRepository.kt, TmdbSettingsStorage(.desktop).kt, TmdbTransport.kt
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::account::{decode_sync_boolean, decode_sync_string, encode_sync_boolean, encode_sync_string, NuvioProfile};
use crate::core::storage::profile_key;
use crate::core::{Core, HttpError, StateFlow, Store};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TmdbSettings {
    pub enabled: bool,
    pub api_key: String,
    pub language: String,
    pub use_trailers: bool,
    pub use_artwork: bool,
    pub use_basic_info: bool,
    pub use_details: bool,
    pub use_credits: bool,
    pub use_productions: bool,
    pub use_networks: bool,
    pub use_episodes: bool,
    pub use_season_posters: bool,
    pub use_more_like_this: bool,
    pub use_collections: bool,
}

impl Default for TmdbSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            api_key: String::new(),
            language: "en".into(),
            use_trailers: true,
            use_artwork: true,
            use_basic_info: true,
            use_details: true,
            use_credits: true,
            use_productions: true,
            use_networks: true,
            use_episodes: true,
            use_season_posters: true,
            use_more_like_this: true,
            use_collections: true,
        }
    }
}

impl TmdbSettings {
    pub fn has_api_key(&self) -> bool {
        !self.api_key.trim().is_empty()
    }
}

const ENABLED_KEY: &str = "tmdb_enabled";
const API_KEY_KEY: &str = "tmdb_api_key";
const LANGUAGE_KEY: &str = "tmdb_language";
const USE_TRAILERS_KEY: &str = "tmdb_use_trailers";
const USE_ARTWORK_KEY: &str = "tmdb_use_artwork";
const USE_BASIC_INFO_KEY: &str = "tmdb_use_basic_info";
const USE_DETAILS_KEY: &str = "tmdb_use_details";
const USE_CREDITS_KEY: &str = "tmdb_use_credits";
const USE_PRODUCTIONS_KEY: &str = "tmdb_use_productions";
const USE_NETWORKS_KEY: &str = "tmdb_use_networks";
const USE_EPISODES_KEY: &str = "tmdb_use_episodes";
const USE_SEASON_POSTERS_KEY: &str = "tmdb_use_season_posters";
const USE_MORE_LIKE_THIS_KEY: &str = "tmdb_use_more_like_this";
const USE_COLLECTIONS_KEY: &str = "tmdb_use_collections";
/// Order of the exported payload, which sync compares as text.
const SYNC_KEYS: [&str; 13] = [
    ENABLED_KEY, LANGUAGE_KEY, USE_TRAILERS_KEY, USE_ARTWORK_KEY, USE_BASIC_INFO_KEY, USE_DETAILS_KEY,
    USE_CREDITS_KEY, USE_PRODUCTIONS_KEY, USE_NETWORKS_KEY, USE_EPISODES_KEY, USE_SEASON_POSTERS_KEY,
    USE_MORE_LIKE_THIS_KEY, USE_COLLECTIONS_KEY,
];

pub struct TmdbSettingsStorage {
    core: Arc<Core>,
}

impl TmdbSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    fn store(&self) -> Arc<Store> { self.core.storage.store("nuvio_tmdb_settings") }
    fn scoped(&self, key: &str) -> String {
        profile_key(key, self.core.app().account.profile_repository.active_profile_id())
    }

    pub fn load_pending_preferences(&self, profile_id: i32) -> Option<String> {
        self.store().get_string(&profile_key("tmdb_pending_preferences", profile_id))
    }
    pub fn save_pending_preferences(&self, profile_id: i32, value: Option<&str>) {
        self.store().put_string(&profile_key("tmdb_pending_preferences", profile_id), value)
    }
    pub fn load_synced_settings(&self, profile_id: i32) -> Option<String> {
        self.store().get_string(&profile_key("synced_profile_settings", profile_id))
    }
    pub fn save_synced_settings(&self, profile_id: i32, value: Option<&str>) {
        self.store().put_string(&profile_key("synced_profile_settings", profile_id), value)
    }
    pub fn load_enabled(&self) -> Option<bool> { self.load_boolean(ENABLED_KEY) }
    pub fn save_enabled(&self, enabled: bool) { self.save_boolean(ENABLED_KEY, enabled) }
    pub fn load_enabled_for_profile(&self, profile_id: i32) -> Option<bool> {
        self.store().get_boolean(&profile_key(ENABLED_KEY, profile_id))
    }
    pub fn load_use_credits_for_profile(&self, profile_id: i32) -> Option<bool> {
        self.store().get_boolean(&profile_key(USE_CREDITS_KEY, profile_id))
    }
    pub fn load_use_productions_for_profile(&self, profile_id: i32) -> Option<bool> {
        self.store().get_boolean(&profile_key(USE_PRODUCTIONS_KEY, profile_id))
    }
    pub fn load_use_networks_for_profile(&self, profile_id: i32) -> Option<bool> {
        self.store().get_boolean(&profile_key(USE_NETWORKS_KEY, profile_id))
    }
    pub fn save_kids_profile_settings(&self, profile_id: i32, api_key: Option<&str>, enabled: Option<bool>, use_credits: Option<bool>, use_productions: Option<bool>, use_networks: Option<bool>) {
        let store = self.store();
        if let Some(v) = api_key { store.put_string(&profile_key(API_KEY_KEY, profile_id), Some(v)); }
        if let Some(v) = enabled { store.put_boolean(&profile_key(ENABLED_KEY, profile_id), v); }
        if let Some(v) = use_credits { store.put_boolean(&profile_key(USE_CREDITS_KEY, profile_id), v); }
        if let Some(v) = use_productions { store.put_boolean(&profile_key(USE_PRODUCTIONS_KEY, profile_id), v); }
        if let Some(v) = use_networks { store.put_boolean(&profile_key(USE_NETWORKS_KEY, profile_id), v); }
    }
    pub fn load_api_key(&self) -> Option<String> { self.load_string(API_KEY_KEY) }
    pub fn save_api_key(&self, api_key: &str) { self.save_string(API_KEY_KEY, api_key) }
    pub fn save_pending_api_key(&self, api_key: &str) {
        let key = self.scoped(API_KEY_KEY);
        let pending = self.scoped("tmdb_pending_api_key");
        self.store().put_strings(&[(key.as_str(), Some(api_key)), (pending.as_str(), Some(api_key))]);
    }
    pub fn load_pending_api_key(&self, profile_id: i32) -> Option<String> {
        self.store().get_string(&profile_key("tmdb_pending_api_key", profile_id))
    }
    pub fn clear_pending_api_key(&self, profile_id: i32, expected: &str) {
        let key = profile_key("tmdb_pending_api_key", profile_id);
        let _ = self.store().update(|edit| {
            if edit.get_string(&key).as_deref() == Some(expected) { edit.remove(&key); }
            Ok::<_, ()>(())
        });
    }
    pub fn load_language(&self) -> Option<String> { self.load_string(LANGUAGE_KEY) }
    pub fn save_language(&self, language: &str) { self.save_string(LANGUAGE_KEY, language) }

    pub fn load_use_trailers(&self) -> Option<bool> { self.load_boolean(USE_TRAILERS_KEY) }
    pub fn save_use_trailers(&self, v: bool) { self.save_boolean(USE_TRAILERS_KEY, v) }
    pub fn load_use_artwork(&self) -> Option<bool> { self.load_boolean(USE_ARTWORK_KEY) }
    pub fn save_use_artwork(&self, v: bool) { self.save_boolean(USE_ARTWORK_KEY, v) }
    pub fn load_use_basic_info(&self) -> Option<bool> { self.load_boolean(USE_BASIC_INFO_KEY) }
    pub fn save_use_basic_info(&self, v: bool) { self.save_boolean(USE_BASIC_INFO_KEY, v) }
    pub fn load_use_details(&self) -> Option<bool> { self.load_boolean(USE_DETAILS_KEY) }
    pub fn save_use_details(&self, v: bool) { self.save_boolean(USE_DETAILS_KEY, v) }
    pub fn load_use_credits(&self) -> Option<bool> { self.load_boolean(USE_CREDITS_KEY) }
    pub fn save_use_credits(&self, v: bool) { self.save_boolean(USE_CREDITS_KEY, v) }
    pub fn load_use_productions(&self) -> Option<bool> { self.load_boolean(USE_PRODUCTIONS_KEY) }
    pub fn save_use_productions(&self, v: bool) { self.save_boolean(USE_PRODUCTIONS_KEY, v) }
    pub fn load_use_networks(&self) -> Option<bool> { self.load_boolean(USE_NETWORKS_KEY) }
    pub fn save_use_networks(&self, v: bool) { self.save_boolean(USE_NETWORKS_KEY, v) }
    pub fn load_use_episodes(&self) -> Option<bool> { self.load_boolean(USE_EPISODES_KEY) }
    pub fn save_use_episodes(&self, v: bool) { self.save_boolean(USE_EPISODES_KEY, v) }
    pub fn load_use_season_posters(&self) -> Option<bool> { self.load_boolean(USE_SEASON_POSTERS_KEY) }
    pub fn save_use_season_posters(&self, v: bool) { self.save_boolean(USE_SEASON_POSTERS_KEY, v) }
    pub fn load_use_more_like_this(&self) -> Option<bool> { self.load_boolean(USE_MORE_LIKE_THIS_KEY) }
    pub fn save_use_more_like_this(&self, v: bool) { self.save_boolean(USE_MORE_LIKE_THIS_KEY, v) }
    pub fn load_use_collections(&self) -> Option<bool> { self.load_boolean(USE_COLLECTIONS_KEY) }
    pub fn save_use_collections(&self, v: bool) { self.save_boolean(USE_COLLECTIONS_KEY, v) }

    fn load_string(&self, key: &str) -> Option<String> { self.store().get_string(&self.scoped(key)) }
    fn save_string(&self, key: &str, value: &str) { self.store().put_string(&self.scoped(key), Some(value)) }
    fn load_boolean(&self, key: &str) -> Option<bool> { self.store().get_boolean(&self.scoped(key)) }
    fn save_boolean(&self, key: &str, value: bool) { self.store().put_boolean(&self.scoped(key), value) }

    pub fn export_to_sync_payload(&self) -> Value {
        let store = self.store();
        let mut out = Map::new();
        for key in SYNC_KEYS {
            let scoped = self.scoped(key);
            if key == LANGUAGE_KEY {
                if let Some(v) = store.get_string(&scoped) { out.insert(key.into(), encode_sync_string(&v)); }
            } else if let Some(v) = store.get_boolean(&scoped) {
                out.insert(key.into(), encode_sync_boolean(v));
            }
        }
        Value::Object(out)
    }

    pub fn replace_from_sync_payload(&self, payload: &Value) {
        let object = payload.as_object().cloned().unwrap_or_default();
        let scoped: Vec<(&str, String)> = SYNC_KEYS.iter().map(|k| (*k, self.scoped(k))).collect();
        let _ = self.store().update(|edit| {
            for (_, s) in &scoped { edit.remove(s); }
            for (key, s) in &scoped {
                if *key == LANGUAGE_KEY {
                    if let Some(v) = decode_sync_string(&object, key) { edit.put_string(s, Some(&v)); }
                } else if let Some(v) = decode_sync_boolean(&object, key) {
                    edit.put_boolean(s, v);
                }
            }
            Ok::<_, ()>(())
        });
    }
}

#[derive(Default)]
struct Loaded {
    has_loaded: bool,
    profile_id: Option<i32>,
}

pub struct TmdbSettingsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<TmdbSettings>,
    /// Kotlin `ProfileRepository.settingsGuard.withLock` (reentrant).
    lock: parking_lot::ReentrantMutex<()>,
    loaded: parking_lot::Mutex<Loaded>,
}

impl TmdbSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(TmdbSettings::default()),
            lock: parking_lot::ReentrantMutex::new(()),
            loaded: Default::default(),
        }
    }

    fn active(&self) -> i32 { self.core.app().account.profile_repository.active_profile_id() }

    pub fn ensure_loaded(&self) {
        let _g = self.lock.lock();
        let id = self.active();
        {
            let loaded = self.loaded.lock();
            if loaded.has_loaded && loaded.profile_id == Some(id) { return; }
        }
        self.load_from_disk();
    }

    pub fn on_profile_changed(&self) {
        let _g = self.lock.lock();
        self.load_from_disk();
    }

    pub fn clear_local_state(&self) {
        let _g = self.lock.lock();
        *self.loaded.lock() = Loaded::default();
        self.ui_state.set(TmdbSettings::default());
    }

    pub fn snapshot(&self) -> TmdbSettings {
        let _g = self.lock.lock();
        self.ensure_loaded();
        self.ui_state.value()
    }

    /// Called only after KidsScreen has validated the key and saved the kids policy.
    pub fn configure_kids_profile(&self, profile_id: i32, validated_api_key: &str, enable_by_default: bool) {
        if validated_api_key.trim().is_empty() { return; }
        let off = enable_by_default.then_some(false);
        self.core.app().metadata.tmdb_settings_storage.save_kids_profile_settings(
            profile_id, None, enable_by_default.then_some(true), off, off, off,
        );
        if self.active() == profile_id { self.on_profile_changed(); }
    }

    pub fn has_effective_access(&self) -> bool { self.core.app().metadata.tmdb_transport.has_access() }
    pub fn has_proxy_access(&self) -> bool { self.core.app().metadata.tmdb_transport.has_proxy_access() }

    pub fn effective_api_key(&self) -> String {
        let key = self.snapshot().api_key;
        if key.trim().is_empty() { crate::core::config::TMDB_API_KEY.to_string() } else { key }
    }

    fn mark_preferences_changed(&self) {
        self.core.app().account.profile_settings_sync.mark_integration_preferences_changed();
    }

    pub fn set_enabled(&self, value: bool) {
        let _g = self.lock.lock();
        self.ensure_loaded();
        let mut next = self.ui_state.value();
        if next.enabled == value { return; }
        self.core.app().metadata.tmdb_settings_storage.save_enabled(value);
        self.mark_preferences_changed();
        next.enabled = value;
        self.ui_state.set(next);
        self.invalidate_metadata();
    }

    pub fn set_api_key(&self, value: &str) { self.set_api_key_inner(value, false) }
    pub fn set_api_key_from_sync(&self, value: &str) { self.set_api_key_inner(value, true) }

    fn set_api_key_inner(&self, value: &str, from_sync: bool) {
        let _g = self.lock.lock();
        self.ensure_loaded();
        let normalized = value.trim().to_string();
        let mut next = self.ui_state.value();
        if next.api_key == normalized { return; }
        let app = self.core.app();
        if from_sync {
            app.metadata.tmdb_settings_storage.save_api_key(&normalized);
        } else {
            app.metadata.tmdb_settings_storage.save_pending_api_key(&normalized);
        }
        next.api_key = normalized;
        self.ui_state.set(next);
        self.invalidate_metadata();
    }

    pub fn set_language(&self, value: &str) {
        let _g = self.lock.lock();
        self.ensure_loaded();
        let normalized = normalize_language(Some(value));
        let mut next = self.ui_state.value();
        if next.language == normalized { return; }
        next.language = normalized.clone();
        self.ui_state.set(next);
        self.core.app().metadata.tmdb_settings_storage.save_language(&normalized);
        self.mark_preferences_changed();
        self.invalidate_metadata();
    }

    pub fn set_use_trailers(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_trailers, TmdbSettingsStorage::save_use_trailers) }
    pub fn set_use_artwork(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_artwork, TmdbSettingsStorage::save_use_artwork) }
    pub fn set_use_basic_info(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_basic_info, TmdbSettingsStorage::save_use_basic_info) }
    pub fn set_use_details(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_details, TmdbSettingsStorage::save_use_details) }
    pub fn set_use_credits(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_credits, TmdbSettingsStorage::save_use_credits) }
    pub fn set_use_productions(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_productions, TmdbSettingsStorage::save_use_productions) }
    pub fn set_use_networks(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_networks, TmdbSettingsStorage::save_use_networks) }
    pub fn set_use_episodes(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_episodes, TmdbSettingsStorage::save_use_episodes) }
    pub fn set_use_season_posters(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_season_posters, TmdbSettingsStorage::save_use_season_posters) }
    pub fn set_use_more_like_this(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_more_like_this, TmdbSettingsStorage::save_use_more_like_this) }
    pub fn set_use_collections(&self, value: bool) { self.set_boolean(value, |s| &mut s.use_collections, TmdbSettingsStorage::save_use_collections) }

    fn set_boolean(&self, value: bool, field: fn(&mut TmdbSettings) -> &mut bool, persist: fn(&TmdbSettingsStorage, bool)) {
        let _g = self.lock.lock();
        self.ensure_loaded();
        let mut next = self.ui_state.value();
        if *field(&mut next) == value { return; }
        *field(&mut next) = value;
        persist(&self.core.app().metadata.tmdb_settings_storage, value);
        self.mark_preferences_changed();
        self.ui_state.set(next);
        self.invalidate_metadata();
    }

    fn load_from_disk(&self) {
        let app = self.core.app();
        let storage = &app.metadata.tmdb_settings_storage;
        let previous = self.ui_state.value();
        let id = self.active();
        let was_loaded = {
            let mut loaded = self.loaded.lock();
            let was = loaded.has_loaded;
            loaded.has_loaded = true;
            loaded.profile_id = Some(id);
            was
        };
        let stored_language = storage.load_language();
        let not_kids = !app
            .account
            .profile_repository
            .state
            .with(|s| s.active_profile.as_ref().is_some_and(|p| p.kids_enabled));
        let next = TmdbSettings {
            enabled: storage.load_enabled().unwrap_or(!not_kids),
            api_key: storage.load_api_key().map(|k| k.trim().to_string()).unwrap_or_default(),
            language: stored_language.map(|l| normalize_language(Some(&l))).unwrap_or_else(|| "en".into()),
            use_trailers: storage.load_use_trailers().unwrap_or(true),
            use_artwork: storage.load_use_artwork().unwrap_or(true),
            use_basic_info: storage.load_use_basic_info().unwrap_or(true),
            use_details: storage.load_use_details().unwrap_or(true),
            use_credits: storage.load_use_credits().unwrap_or(not_kids),
            use_productions: storage.load_use_productions().unwrap_or(not_kids),
            use_networks: storage.load_use_networks().unwrap_or(not_kids),
            use_episodes: storage.load_use_episodes().unwrap_or(true),
            use_season_posters: storage.load_use_season_posters().unwrap_or(true),
            use_more_like_this: storage.load_use_more_like_this().unwrap_or(true),
            use_collections: storage.load_use_collections().unwrap_or(true),
        };
        let changed = previous != next;
        self.ui_state.set(next);
        if was_loaded && changed { self.invalidate_metadata(); }
    }

    fn invalidate_metadata(&self) {
        let app = self.core.app();
        app.content.meta_details_repository.clear();
        app.watch.continue_watching_enrichment_cache.clear_all(self.active());
    }
}

/// TmdbTransport.kt
pub struct TmdbTransport {
    core: Arc<Core>,
    /// Real value "https://api.themoviedb.org/3"; tests replace it.
    pub base_url: parking_lot::RwLock<String>,
    /// Kotlin `TmdbRequestLimiter`.
    pub limiter: tokio::sync::Semaphore,
}

impl TmdbTransport {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            base_url: parking_lot::RwLock::new("https://api.themoviedb.org/3".into()),
            limiter: tokio::sync::Semaphore::new(3),
        }
    }

    fn active_profile(&self) -> Option<NuvioProfile> {
        self.core.app().account.profile_repository.state.with(|s| s.active_profile.clone())
    }

    pub fn has_proxy_access(&self) -> bool { kids_tmdb_proxy_url(self.active_profile().as_ref()).is_some() }

    pub fn has_access(&self) -> bool {
        self.has_proxy_access() || !self.core.app().metadata.tmdb_settings_repository.effective_api_key().trim().is_empty()
    }

    /// `api_key = None` is Kotlin's default, the effective key. A bad status is an `HttpError`.
    pub async fn get(&self, endpoint: &str, query: &[(String, String)], api_key: Option<&str>) -> anyhow::Result<String> {
        let key = match api_key {
            Some(k) => k.to_string(),
            None => self.core.app().metadata.tmdb_settings_repository.effective_api_key(),
        };
        let profile = self.active_profile();
        let Some(proxy) = kids_tmdb_proxy_url(profile.as_ref()) else {
            anyhow::ensure!(!key.trim().is_empty(), "Configure a TMDB API key to use enrichment.");
            let base = self.base_url.read().clone();
            let url = super::tmdb_service::build_tmdb_url_with_base(&base, endpoint, &key, query);
            return Ok(self.core.http.get_text(&url, &[("Accept", "application/json")]).await?);
        };
        // The proxy may only be used by the profile that supplied its configuration.
        let owner = profile.ok_or_else(|| anyhow::anyhow!("Sign in to use KidsScreen enrichment."))?;
        let token = self
            .core
            .supabase
            .current_session()
            .map(|s| s.access_token().to_string())
            .ok_or_else(|| anyhow::anyhow!("Sign in to use KidsScreen enrichment."))?;
        let query_object: Map<String, Value> = query.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
        let body = json!({ "endpoint": endpoint, "query": Value::Object(query_object) });
        let auth = format!("Bearer {token}");
        let response = self
            .core
            .http
            .post_json(&proxy, &[("Authorization", auth.as_str()), ("Accept", "application/json")], &body)
            .await?;
        if !response.is_success() {
            let status = response.status;
            if status == 404 {
                return Err(HttpError::Status { status: 404, body: "This title is unavailable for the kids profile.".into() }.into());
            }
            if status == 401 || status == 403 {
                anyhow::bail!("Sign in to Nuvio to use KidsScreen enrichment.");
            }
            anyhow::bail!("KidsScreen enrichment is unavailable. Check your connection and sign-in.");
        }
        let same = self.active_profile().is_some_and(|p| {
            p.user_id == owner.user_id && p.profile_index == owner.profile_index && p.kids_config_id == owner.kids_config_id
        });
        anyhow::ensure!(same, "Profile changed during enrichment.");
        Ok(response.text())
    }
}

/// `kidsTmdbProxyUrl(profile)`: never forward a Nuvio session token to an arbitrary synced/custom URL.
pub fn kids_tmdb_proxy_url(profile: Option<&NuvioProfile>) -> Option<String> {
    let profile = profile?;
    if !profile.kids_enabled { return None; }
    let id = profile.kids_config_id.as_deref().filter(|id| {
        id.len() == 43 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })?;
    let service = url::Url::parse(profile.kids_service_url.as_deref()?).ok()?;
    if service.scheme() != "https"
        || service.host_str() != Some("kids-screen.vercel.app")
        || service.port_or_known_default() != Some(443)
        || !service.username().is_empty()
        || service.password().is_some_and(|p| !p.is_empty())
        || service.query().is_some_and(|q| !q.is_empty())
        || service.fragment().is_some_and(|f| !f.is_empty())
        || !matches!(service.path(), "" | "/")
    {
        return None;
    }
    Some(format!("https://kids-screen.vercel.app/v1/configurations/{id}/tmdb"))
}

pub fn normalize_language(value: Option<&str>) -> String {
    value.map(|v| v.trim().replace('_', "-")).unwrap_or_default()
}

/// TmdbTransportTest.kt
#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn only_the_pinned_https_kids_screen_origin_gets_a_proxy_url() {
        let id = "A".repeat(43);
        let profile = |enabled: bool, service: Option<&str>, config: Option<&str>| NuvioProfile {
            profile_index: 2,
            kids_enabled: enabled,
            kids_service_url: service.map(str::to_string),
            kids_config_id: config.map(str::to_string),
            ..Default::default()
        };
        let url = |p: NuvioProfile| kids_tmdb_proxy_url(Some(&p));
        let origin = Some("https://kids-screen.vercel.app");
        assert_eq!(
            url(profile(true, origin, Some(&id))),
            Some(format!("https://kids-screen.vercel.app/v1/configurations/{id}/tmdb"))
        );
        // A synced custom service address must never receive a Nuvio session token.
        for service in [
            Some("https://evil.example"),
            Some("https://kids-screen.vercel.app.evil.example"),
            Some("http://kids-screen.vercel.app"),
            Some("https://kids-screen.vercel.app/path"),
            Some("https://kids-screen.vercel.app?next=https://evil.example"),
            Some("https://user:pass@kids-screen.vercel.app"),
            Some("https://kids-screen.vercel.app:8443"),
            None,
        ] {
            assert_eq!(url(profile(true, service, Some(&id))), None, "{service:?}");
        }
        assert_eq!(url(profile(false, origin, Some(&id))), None);
        let bad = "!".repeat(43);
        for config in [None, Some("short"), Some(bad.as_str())] {
            assert_eq!(url(profile(true, origin, config)), None);
        }
        assert_eq!(kids_tmdb_proxy_url(None), None);
    }
}
