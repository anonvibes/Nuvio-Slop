//! Port of DebridSettingsRepository.kt + DebridSettingsStorage(.desktop).kt.
use std::sync::Arc;

use crate::core::{Core, StateFlow};
use super::{DebridSettings, DebridStreamPreferences};

/// Kotlin `object DebridSettingsStorage` (desktop store).
pub struct DebridSettingsStorage { #[allow(dead_code)] core: Arc<Core> }
impl DebridSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load_enabled(&self) -> Option<bool> { todo!() }
    pub fn save_enabled(&self, _enabled: bool) { todo!() }
    pub fn load_cloud_library_enabled(&self) -> Option<bool> { todo!() }
    pub fn save_cloud_library_enabled(&self, _enabled: bool) { todo!() }
    pub fn load_preferred_resolver_provider_id(&self) -> Option<String> { todo!() }
    pub fn save_preferred_resolver_provider_id(&self, _provider_id: &str) { todo!() }
    pub fn load_provider_api_key(&self, _provider_id: &str) -> Option<String> { todo!() }
    pub fn save_provider_api_key(&self, _provider_id: &str, _api_key: &str) { todo!() }
    pub fn load_instant_playback_preparation_limit(&self) -> Option<i32> { todo!() }
    pub fn save_instant_playback_preparation_limit(&self, _limit: i32) { todo!() }
    pub fn load_stream_max_results(&self) -> Option<i32> { todo!() }
    pub fn save_stream_max_results(&self, _max_results: i32) { todo!() }
    pub fn load_stream_sort_mode(&self) -> Option<String> { todo!() }
    pub fn save_stream_sort_mode(&self, _mode: &str) { todo!() }
    pub fn load_stream_minimum_quality(&self) -> Option<String> { todo!() }
    pub fn save_stream_minimum_quality(&self, _quality: &str) { todo!() }
    pub fn load_stream_dolby_vision_filter(&self) -> Option<String> { todo!() }
    pub fn save_stream_dolby_vision_filter(&self, _filter: &str) { todo!() }
    pub fn load_stream_hdr_filter(&self) -> Option<String> { todo!() }
    pub fn save_stream_hdr_filter(&self, _filter: &str) { todo!() }
    pub fn load_stream_codec_filter(&self) -> Option<String> { todo!() }
    pub fn save_stream_codec_filter(&self, _filter: &str) { todo!() }
    pub fn load_stream_preferences(&self) -> Option<String> { todo!() }
    pub fn save_stream_preferences(&self, _preferences: &str) { todo!() }
    pub fn load_stream_name_template(&self) -> Option<String> { todo!() }
    pub fn save_stream_name_template(&self, _template: &str) { todo!() }
    pub fn load_stream_description_template(&self) -> Option<String> { todo!() }
    pub fn save_stream_description_template(&self, _template: &str) { todo!() }
    pub fn load_pending_device_authorization(&self, _provider_id: &str) -> Option<String> { todo!() }
    pub fn save_pending_device_authorization(&self, _provider_id: &str, _payload: &str) { todo!() }
    pub fn clear_pending_device_authorization(&self, _provider_id: &str) { todo!() }
    pub fn export_to_sync_payload(&self) -> serde_json::Map<String, serde_json::Value> { todo!() }
    pub fn replace_from_sync_payload(&self, _payload: &serde_json::Map<String, serde_json::Value>) { todo!() }
}

/// Kotlin `object DebridSettingsRepository`.
pub struct DebridSettingsRepository {
    #[allow(dead_code)] core: Arc<Core>,
    pub ui_state: StateFlow<DebridSettings>,
}
impl DebridSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(DebridSettings::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn snapshot(&self) -> DebridSettings { todo!() }
    pub fn set_enabled(&self, _value: bool) { todo!() }
    pub fn set_cloud_library_enabled(&self, _value: bool) { todo!() }
    pub fn set_provider_api_key(&self, _provider_id: &str, _value: &str) { todo!() }
    pub fn set_torbox_api_key(&self, _value: &str) { todo!() }
    pub fn set_real_debrid_api_key(&self, _value: &str) { todo!() }
    pub fn set_premiumize_api_key(&self, _value: &str) { todo!() }
    pub fn set_preferred_resolver_provider_id(&self, _provider_id: &str) { todo!() }
    pub fn set_instant_playback_preparation_limit(&self, _value: i32) { todo!() }
    pub fn set_stream_preferences(&self, _value: DebridStreamPreferences) { todo!() }
    pub fn set_stream_name_template(&self, _value: &str) { todo!() }
    pub fn set_stream_description_template(&self, _value: &str) { todo!() }
    pub fn set_stream_templates(&self, _name_template: &str, _description_template: &str) { todo!() }
    pub fn reset_stream_templates(&self) { todo!() }
}
