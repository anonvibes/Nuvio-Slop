//! TmdbSettings.kt, TmdbSettingsRepository.kt, TmdbSettingsStorage(.desktop).kt, TmdbTransport.kt
use std::sync::Arc;

use serde_json::Value;

use crate::core::{Core, StateFlow};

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

pub struct TmdbSettingsStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl TmdbSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load_pending_preferences(&self, _profile_id: i32) -> Option<String> { todo!() }
    pub fn save_pending_preferences(&self, _profile_id: i32, _value: Option<&str>) { todo!() }
    pub fn load_synced_settings(&self, _profile_id: i32) -> Option<String> { todo!() }
    pub fn save_synced_settings(&self, _profile_id: i32, _value: Option<&str>) { todo!() }
    pub fn load_enabled(&self) -> Option<bool> { todo!() }
    pub fn save_enabled(&self, _enabled: bool) { todo!() }
    pub fn load_enabled_for_profile(&self, _profile_id: i32) -> Option<bool> { todo!() }
    pub fn load_use_credits_for_profile(&self, _profile_id: i32) -> Option<bool> { todo!() }
    pub fn load_use_productions_for_profile(&self, _profile_id: i32) -> Option<bool> { todo!() }
    pub fn load_use_networks_for_profile(&self, _profile_id: i32) -> Option<bool> { todo!() }
    pub fn save_kids_profile_settings(&self, _profile_id: i32, _api_key: Option<&str>, _enabled: Option<bool>, _use_credits: Option<bool>, _use_productions: Option<bool>, _use_networks: Option<bool>) { todo!() }
    pub fn load_api_key(&self) -> Option<String> { todo!() }
    pub fn save_api_key(&self, _api_key: &str) { todo!() }
    pub fn save_pending_api_key(&self, _api_key: &str) { todo!() }
    pub fn load_pending_api_key(&self, _profile_id: i32) -> Option<String> { todo!() }
    pub fn clear_pending_api_key(&self, _profile_id: i32, _expected: &str) { todo!() }
    pub fn load_language(&self) -> Option<String> { todo!() }
    pub fn save_language(&self, _language: &str) { todo!() }
    pub fn export_to_sync_payload(&self) -> Value { todo!() }
    pub fn replace_from_sync_payload(&self, _payload: &Value) { todo!() }
}

pub struct TmdbSettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<TmdbSettings>,
}

impl TmdbSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(TmdbSettings::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn snapshot(&self) -> TmdbSettings { todo!() }
    pub fn configure_kids_profile(&self, _profile_id: i32, _validated_api_key: &str, _enable_by_default: bool) { todo!() }
    pub fn has_effective_access(&self) -> bool { todo!() }
    pub fn has_proxy_access(&self) -> bool { todo!() }
    pub fn effective_api_key(&self) -> String { todo!() }
    pub fn set_enabled(&self, _value: bool) { todo!() }
    pub fn set_api_key(&self, _value: &str) { todo!() }
    pub fn set_api_key_from_sync(&self, _value: &str) { todo!() }
    pub fn set_language(&self, _value: &str) { todo!() }
    pub fn set_use_trailers(&self, _value: bool) { todo!() }
    pub fn set_use_artwork(&self, _value: bool) { todo!() }
    pub fn set_use_basic_info(&self, _value: bool) { todo!() }
    pub fn set_use_details(&self, _value: bool) { todo!() }
    pub fn set_use_credits(&self, _value: bool) { todo!() }
    pub fn set_use_productions(&self, _value: bool) { todo!() }
    pub fn set_use_networks(&self, _value: bool) { todo!() }
    pub fn set_use_episodes(&self, _value: bool) { todo!() }
    pub fn set_use_season_posters(&self, _value: bool) { todo!() }
    pub fn set_use_more_like_this(&self, _value: bool) { todo!() }
    pub fn set_use_collections(&self, _value: bool) { todo!() }
}

/// TmdbTransport.kt
pub struct TmdbTransport {
    #[allow(dead_code)]
    core: Arc<Core>,
    /// Real value "https://api.themoviedb.org/3"; tests replace it.
    pub base_url: parking_lot::RwLock<String>,
}

impl TmdbTransport {
    pub fn new(core: Arc<Core>) -> Self { Self { core, base_url: parking_lot::RwLock::new("https://api.themoviedb.org/3".into()) } }
    pub fn has_proxy_access(&self) -> bool { todo!() }
    pub fn has_access(&self) -> bool { todo!() }
    pub async fn get(&self, _endpoint: &str, _query: &[(String, String)], _api_key: Option<&str>) -> anyhow::Result<String> { todo!() }
}

/// `kidsTmdbProxyUrl(profile)`
pub fn kids_tmdb_proxy_url(_profile: Option<&crate::account::NuvioProfile>) -> Option<String> { todo!() }
pub fn normalize_language(_value: Option<&str>) -> String { todo!() }
