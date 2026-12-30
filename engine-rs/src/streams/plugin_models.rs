//! Port of plugins/PluginModels.kt, PluginMediaType.kt, PluginContentIds.kt.
use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub name: String,
    pub version: String,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub author: Option<String>,
    #[serde(default)] pub scrapers: Vec<PluginManifestScraper>,
}

fn default_supported_types() -> Vec<String> { vec!["movie".into(), "tv".into()] }
fn default_true() -> bool { true }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifestScraper {
    pub id: String,
    pub name: String,
    #[serde(default)] pub description: Option<String>,
    pub version: String,
    pub filename: String,
    #[serde(default = "default_supported_types")] pub supported_types: Vec<String>,
    #[serde(default = "default_true")] pub enabled: bool,
    #[serde(default)] pub has_settings: bool,
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub content_language: Option<Vec<String>>,
    #[serde(default)] pub supported_platforms: Option<Vec<String>>,
    #[serde(default)] pub disabled_platforms: Option<Vec<String>>,
    #[serde(default)] pub formats: Option<Vec<String>>,
    #[serde(default)] pub supported_formats: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PluginRepositoryItem {
    pub manifest_url: String,
    pub name: String,
    pub description: Option<String>,
    pub version: Option<String>,
    pub scraper_count: i32,
    pub last_updated: i64,
    pub is_refreshing: bool,
    pub error_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PluginScraper {
    pub id: String,
    pub repository_url: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub filename: String,
    pub supported_types: Vec<String>,
    pub enabled: bool,
    pub manifest_enabled: bool,
    pub has_settings: bool,
    pub logo: Option<String>,
    pub content_language: Vec<String>,
    pub formats: Option<Vec<String>>,
    pub code: String,
}
impl PluginScraper {
    pub fn supports_type(&self, _type_: &str) -> bool { todo!() }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRuntimeResult {
    pub title: String,
    #[serde(default)] pub name: Option<String>,
    pub url: String,
    #[serde(default)] pub quality: Option<String>,
    #[serde(default)] pub size: Option<String>,
    #[serde(default)] pub language: Option<String>,
    #[serde(default)] pub provider: Option<String>,
    #[serde(default, rename = "type")] pub type_: Option<String>,
    #[serde(default)] pub seeders: Option<i32>,
    #[serde(default)] pub peers: Option<i32>,
    #[serde(default)] pub info_hash: Option<String>,
    #[serde(default)] pub headers: Option<BTreeMap<String, String>>,
    #[serde(default)] pub subtitles: Option<Vec<PluginSubtitleResult>>,
    #[serde(default)] pub clear_keys: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSubtitleResult {
    pub url: String,
    pub language: String,
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub headers: Option<BTreeMap<String, String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PluginsUiState {
    pub plugins_enabled: bool,
    pub group_streams_by_repository: bool,
    pub repositories: Vec<PluginRepositoryItem>,
    pub scrapers: Vec<PluginScraper>,
}
impl Default for PluginsUiState {
    fn default() -> Self {
        Self { plugins_enabled: true, group_streams_by_repository: false, repositories: Vec::new(), scrapers: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AddPluginRepositoryResult {
    Success { repository: PluginRepositoryItem },
    Error { message: String },
}

/// Saved form (store JSON); field names as Kotlin `StoredPluginsState`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPluginsState {
    #[serde(default = "default_true")] pub plugins_enabled: bool,
    #[serde(default)] pub group_streams_by_repository: bool,
    #[serde(default)] pub repositories: Vec<StoredPluginRepository>,
    #[serde(default)] pub scrapers: Vec<StoredPluginScraper>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPluginRepository {
    pub manifest_url: String,
    pub name: String,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub version: Option<String>,
    #[serde(default)] pub scraper_count: i32,
    #[serde(default)] pub last_updated: i64,
}

/// Stage 2: copy the remaining Kotlin fields of StoredPluginScraper exactly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPluginScraper {
    pub id: String,
    pub repository_url: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub filename: String,
    pub supported_types: Vec<String>,
    pub enabled: bool,
    pub manifest_enabled: bool,
    #[serde(default)] pub has_settings: bool,
}

/// Kotlin internal `pluginContentId(...)`; stage 2 copies the exact parameters.
pub fn plugin_content_id(_media_type: &str, _tmdb_id: &str, _season: Option<i32>, _episode: Option<i32>) -> String { todo!() }
