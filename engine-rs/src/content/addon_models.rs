//! AddonModels.kt, AddonCatalogRequirements.kt, AddonTransportUrls.kt, ManagedProfileAddons.kt (stage 1: signatures).
#![allow(dead_code, unused_variables)]

use serde::{Deserialize, Serialize};

pub const ADDON_PLAYER_RESOURCE: &str = "player";
pub const ADDON_LIBRARY_RESOURCE: &str = "library";
pub const RECOMMENDED_SUBTITLES_URL: &str = "";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonManifest {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub logo_url: Option<String>,
    pub resources: Vec<AddonResource>,
    pub types: Vec<String>,
    #[serde(default)]
    pub id_prefixes: Vec<String>,
    #[serde(default)]
    pub catalogs: Vec<AddonCatalog>,
    #[serde(default)]
    pub behavior_hints: AddonBehaviorHints,
    pub transport_url: String,
}

impl AddonManifest {
    pub fn supports_resource(&self, name: &str, type_: &str, id: &str) -> bool { todo!() }
    pub fn is_tracking_addon(&self) -> bool { todo!() }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonResource {
    pub name: String,
    pub types: Vec<String>,
    #[serde(default)]
    pub id_prefixes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonCatalog {
    #[serde(rename = "type")]
    pub type_: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub extra: Vec<AddonExtraProperty>,
    #[serde(default)]
    pub extra_required: Vec<String>,
    #[serde(default)]
    pub show_in_home: Option<bool>,
}

impl AddonCatalog {
    pub fn required_extra_names(&self) -> Vec<String> { todo!() }
    pub fn requires_extra(&self, name: &str) -> bool { todo!() }
    pub fn is_search_only_catalog(&self) -> bool { todo!() }
    pub fn required_genre_default(&self) -> Option<String> { todo!() }
    pub fn can_be_requested_with(&self, genre: Option<&str>) -> bool { todo!() }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonExtraProperty {
    pub name: String,
    #[serde(default)]
    pub is_required: bool,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub options_limit: Option<i32>,
    #[serde(default)]
    pub default_value: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonBehaviorHints {
    #[serde(default)]
    pub configurable: bool,
    #[serde(default)]
    pub configuration_required: bool,
    #[serde(default)]
    pub adult: bool,
    #[serde(default)]
    pub p2p: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ManagedAddon {
    pub manifest_url: String,
    pub manifest: Option<AddonManifest>,
    pub user_set_name: Option<String>,
    pub enabled: bool,
    pub is_refreshing: bool,
    pub error_message: Option<String>,
}

impl ManagedAddon {
    pub fn is_active(&self) -> bool { todo!() }
    pub fn display_title(&self) -> String { todo!() }
    pub fn needs_initial_manifest_fetch(&self) -> bool { todo!() }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddonsUiState {
    pub addons: Vec<ManagedAddon>,
    pub profile_load_pending: bool,
    pub profile_load_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AddAddonResult {
    Success(AddonManifest),
    TrackingConsentRequired(AddonManifest),
    Error(String),
}

/// Kotlin `@Serializable AddonRow` (server table `addons` / profile snapshot).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AddonRow {
    pub url: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(rename = "sort_order", default)]
    pub sort_order: i32,
}

fn default_true() -> bool { true }

// List<ManagedAddon> extension functions.
pub fn enabled_addons(addons: &[ManagedAddon]) -> Vec<ManagedAddon> { todo!() }
pub fn has_pending_enabled_manifests(addons: &[ManagedAddon]) -> bool { todo!() }
pub fn is_waiting_for_first_enabled_manifest(addons: &[ManagedAddon]) -> bool { todo!() }
pub fn first_enabled_manifest_error(addons: &[ManagedAddon]) -> Option<String> { todo!() }

// AddonTransportUrls.kt
pub fn addon_transport_base_url(manifest_url: &str) -> String { todo!() }
pub fn build_addon_resource_url(manifest_url: &str, resource: &str, type_: &str, id: &str, extra_path_segment: Option<&str>) -> String { todo!() }
pub fn encode_addon_path_segment(value: &str) -> String { todo!() }
pub fn encode_unsafe_http_url_characters(value: &str) -> String { todo!() }

// AddonRepository.kt top-level helpers
pub fn ensure_manifest_suffix(url: &str) -> String { todo!() }
pub fn dedupe_manifest_urls(urls: &[String]) -> Vec<String> { todo!() }

// ManagedProfileAddons.kt
pub fn reconcile_managed_profile_addons(rows: &[AddonRow], profile: Option<&crate::account::NuvioProfile>) -> Vec<AddonRow> { todo!() }
pub fn is_managed_subtitles_url(url: &str) -> bool { todo!() }
pub fn with_recommended_subtitles(rows: &[AddonRow]) -> Vec<AddonRow> { todo!() }
pub fn is_kids_conflicting_addon(row: &AddonRow) -> bool { todo!() }
pub fn reconcile_profile_addons(rows: &[AddonRow], profile: Option<&crate::account::NuvioProfile>) -> Vec<AddonRow> { todo!() }
