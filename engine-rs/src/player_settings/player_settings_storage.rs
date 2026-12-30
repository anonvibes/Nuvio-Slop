//! Port of PlayerSettingsStorage(.desktop).kt, store "nuvio_player_settings" (profile-scoped keys).
//! Typed load/save pairs mirror the Kotlin expect object; stage 2 adds every pair. Generic accessors
//! below let callers reach any Kotlin key by its exact name.

use std::sync::Arc;

use crate::core::Core;

pub struct PlayerSettingsStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl PlayerSettingsStorage {
    pub const STORE_NAME: &'static str = "nuvio_player_settings";
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_pending_external_playback(&self) -> Option<String> { todo!() }
    pub fn save_pending_external_playback(&self, value: Option<&str>) { let _ = value; todo!() }
    pub fn load_custom_player_path(&self) -> Option<String> { todo!() }
    pub fn save_custom_player_path(&self, path: Option<&str>) { let _ = path; todo!() }
    pub fn load_addon_subtitle_startup_mode(&self) -> Option<String> { todo!() }
    pub fn save_addon_subtitle_startup_mode(&self, mode: &str) { let _ = mode; todo!() }
    /// Every other Kotlin `loadX(): Boolean?` / `saveX(Boolean)`, by Kotlin key base name.
    pub fn load_bool(&self, key: &str) -> Option<bool> { let _ = key; todo!() }
    pub fn save_bool(&self, key: &str, value: bool) { let _ = (key, value); todo!() }
    pub fn load_int(&self, key: &str) -> Option<i32> { let _ = key; todo!() }
    pub fn save_int(&self, key: &str, value: i32) { let _ = (key, value); todo!() }
    pub fn load_float(&self, key: &str) -> Option<f32> { let _ = key; todo!() }
    pub fn save_float(&self, key: &str, value: f32) { let _ = (key, value); todo!() }
    pub fn load_string(&self, key: &str) -> Option<String> { let _ = key; todo!() }
    pub fn save_string(&self, key: &str, value: Option<&str>) { let _ = (key, value); todo!() }
    pub fn load_string_set(&self, key: &str) -> Option<Vec<String>> { let _ = key; todo!() }
    pub fn save_string_set(&self, key: &str, value: &[String]) { let _ = (key, value); todo!() }
}
