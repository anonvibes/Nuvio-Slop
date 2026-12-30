//! HomeCatalogSettingsRepository.kt, HomeCatalogSettingsStorage(.desktop).kt, HomeCatalogSettingsSyncService.kt.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::content::ManagedAddon;
use crate::core::{Core, StateFlow};
use crate::home::{Collection, HomeCatalogDefinition};

pub const HOME_CATALOG_SETTINGS_STORE: &str = "nuvio_home_catalog_settings";

#[derive(Clone, Debug, PartialEq)]
pub struct HomeCatalogSettingsItem {
    pub key: String,
    pub default_title: String,
    pub addon_name: String,
    pub custom_title: String,
    pub enabled: bool,
    pub hero_source_enabled: bool,
    pub order: i32,
    pub is_collection: bool,
    pub collection_id: Option<String>,
    pub is_pinned_to_top: bool,
    pub can_reorder: bool,
    pub addon_key: Option<String>,
}

impl HomeCatalogSettingsItem {
    pub fn display_title(&self) -> &str {
        if self.custom_title.trim().is_empty() { &self.default_title } else { &self.custom_title }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HomeCatalogSettingsUiState {
    pub hero_enabled: bool,
    pub show_catalog_type: bool,
    pub hide_unreleased_content: bool,
    pub follow_addons_order: bool,
    pub items: Vec<HomeCatalogSettingsItem>,
}

impl Default for HomeCatalogSettingsUiState {
    fn default() -> Self {
        Self { hero_enabled: true, show_catalog_type: true, hide_unreleased_content: false, follow_addons_order: false, items: Vec::new() }
    }
}

fn default_true() -> bool {
    true
}
fn default_profile_id() -> i32 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncCatalogItem {
    #[serde(rename = "addon_id")]
    pub addon_id: String,
    #[serde(rename = "type")]
    pub r#type: String,
    #[serde(rename = "catalog_id")]
    pub catalog_id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub order: i32,
    #[serde(rename = "custom_title", default)]
    pub custom_title: String,
    #[serde(rename = "is_collection", default)]
    pub is_collection: bool,
    #[serde(rename = "collection_id", default)]
    pub collection_id: String,
    #[serde(default)]
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncHomeCatalogPayload {
    #[serde(rename = "show_catalog_type", default = "default_true")]
    pub show_catalog_type: bool,
    #[serde(rename = "hide_unreleased_content", default)]
    pub hide_unreleased_content: bool,
    #[serde(default)]
    pub items: Vec<SyncCatalogItem>,
}

impl Default for SyncHomeCatalogPayload {
    fn default() -> Self {
        Self { show_catalog_type: true, hide_unreleased_content: false, items: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SupabaseHomeCatalogSettingsBlob {
    #[serde(rename = "profile_id", default = "default_profile_id")]
    pub profile_id: i32,
    #[serde(rename = "settings_json", default)]
    pub settings_json: serde_json::Map<String, serde_json::Value>,
}

/// Kotlin `HomeCatalogSettingsStorage` (desktop store `nuvio_home_catalog_settings`).
pub struct HomeCatalogSettingsStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl HomeCatalogSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_payload(&self) -> Option<String> {
        todo!()
    }
    pub fn save_payload(&self, payload: &str) {
        let _ = payload;
        todo!()
    }
}

/// Kotlin `object HomeCatalogSettingsRepository`.
pub struct HomeCatalogSettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub storage: HomeCatalogSettingsStorage,
    pub ui_state: StateFlow<HomeCatalogSettingsUiState>,
}

impl HomeCatalogSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { storage: HomeCatalogSettingsStorage::new(core.clone()), core, ui_state: StateFlow::new(Default::default()) }
    }
    pub fn on_profile_changed(&self) {
        todo!()
    }
    pub fn clear_local_state(&self) {
        todo!()
    }
    /// Kotlin default `catalogDefinitions = null`.
    pub async fn sync_catalogs(&self, addons: &[ManagedAddon], catalog_definitions: Option<&[HomeCatalogDefinition]>) {
        let _ = (addons, catalog_definitions);
        todo!()
    }
    /// Kotlin default `addons` = enabled add-ons from the add-on repository (pass None for that).
    pub async fn sync_collections(&self, collections: &[Collection], addons: Option<&[ManagedAddon]>) {
        let _ = (collections, addons);
        todo!()
    }
    pub fn set_hero_enabled(&self, enabled: bool) {
        let _ = enabled;
        todo!()
    }
    pub fn set_show_catalog_type(&self, enabled: bool) {
        let _ = enabled;
        todo!()
    }
    pub fn set_hide_unreleased_content(&self, enabled: bool) {
        let _ = enabled;
        todo!()
    }
    pub fn set_follow_addons_order(&self, enabled: bool) {
        let _ = enabled;
        todo!()
    }
    pub fn set_hero_source_enabled(&self, key: &str, enabled: bool) {
        let _ = (key, enabled);
        todo!()
    }
    pub fn set_enabled(&self, key: &str, enabled: bool) {
        let _ = (key, enabled);
        todo!()
    }
    pub fn set_custom_title(&self, key: &str, title: &str) {
        let _ = (key, title);
        todo!()
    }
    pub fn reset_to_defaults(&self) {
        todo!()
    }
    pub fn move_up(&self, key: &str) {
        let _ = key;
        todo!()
    }
    pub fn move_down(&self, key: &str) {
        let _ = key;
        todo!()
    }
    pub fn move_by_index(&self, from_index: i32, to_index: i32) {
        let _ = (from_index, to_index);
        todo!()
    }
    pub fn export_to_sync_payload(&self) -> SyncHomeCatalogPayload {
        todo!()
    }
    pub fn apply_from_remote(&self, payload: SyncHomeCatalogPayload) {
        let _ = payload;
        todo!()
    }
}

/// Kotlin `object HomeCatalogSettingsSyncService`.
pub struct HomeCatalogSettingsSyncService {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl HomeCatalogSettingsSyncService {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub async fn pull_from_server(&self, profile_id: i32) -> anyhow::Result<()> {
        let _ = profile_id;
        todo!()
    }
    pub async fn seed_profile_from_current(&self, profile_id: i32) -> bool {
        let _ = profile_id;
        todo!()
    }
    /// Kotlin returns false (switched off).
    pub async fn seed_profile_from(&self, source_profile_id: i32, profile_id: i32) -> bool {
        let _ = (source_profile_id, profile_id);
        false
    }
}
