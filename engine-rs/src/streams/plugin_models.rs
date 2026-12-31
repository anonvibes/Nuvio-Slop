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
    pub fn supports_type(&self, type_: &str) -> bool {
        let wanted = normalize_plugin_type(type_);
        self.supported_types.iter().any(|t| normalize_plugin_type(t) == wanted)
    }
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
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub content_language: Vec<String>,
    #[serde(default)] pub formats: Option<Vec<String>>,
    #[serde(default)] pub code: Option<String>,
}

pub const PLUGIN_REPOSITORY_REFRESH_INTERVAL_MS: i64 = 6 * 60 * 60 * 1_000;

pub fn is_plugin_repository_refresh_due(last_updated_epoch_ms: i64, now_epoch_ms: i64) -> bool {
    last_updated_epoch_ms <= 0 || now_epoch_ms.saturating_sub(last_updated_epoch_ms) >= PLUGIN_REPOSITORY_REFRESH_INTERVAL_MS
}

impl PluginsUiState {
    pub fn to_stored(&self) -> StoredPluginsState {
        StoredPluginsState {
            plugins_enabled: self.plugins_enabled,
            group_streams_by_repository: self.group_streams_by_repository,
            repositories: self.repositories.iter().map(|r| StoredPluginRepository {
                manifest_url: r.manifest_url.clone(),
                name: r.name.clone(),
                description: r.description.clone(),
                version: r.version.clone(),
                scraper_count: r.scraper_count,
                last_updated: r.last_updated,
            }).collect(),
            scrapers: self.scrapers.iter().map(PluginScraper::to_stored).collect(),
        }
    }
}

impl PluginScraper {
    pub fn to_stored(&self) -> StoredPluginScraper {
        StoredPluginScraper {
            id: self.id.clone(),
            repository_url: self.repository_url.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            version: self.version.clone(),
            filename: self.filename.clone(),
            supported_types: self.supported_types.clone(),
            enabled: self.enabled,
            manifest_enabled: self.manifest_enabled,
            has_settings: self.has_settings,
            logo: self.logo.clone(),
            content_language: self.content_language.clone(),
            formats: self.formats.clone(),
            code: None,
        }
    }
}

impl StoredPluginScraper {
    /// Kotlin `restorePluginScraper`: the scraper and whether the old inline code must be migrated.
    pub fn restore(&self, load_cached_code: impl Fn(&str) -> Option<String>) -> Option<(PluginScraper, bool)> {
        let code = load_cached_code(&self.id).or_else(|| self.code.clone())?;
        Some((PluginScraper {
            id: self.id.clone(),
            repository_url: self.repository_url.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            version: self.version.clone(),
            filename: self.filename.clone(),
            supported_types: self.supported_types.clone(),
            enabled: self.enabled,
            manifest_enabled: self.manifest_enabled,
            has_settings: self.has_settings,
            logo: self.logo.clone(),
            content_language: self.content_language.clone(),
            formats: self.formats.clone(),
            code,
        }, self.code.is_some()))
    }
}

pub fn normalize_plugin_type(value: &str) -> String {
    let lower = value.to_lowercase();
    match lower.as_str() {
        "series" | "show" | "other" => "tv".into(),
        _ => lower,
    }
}

/// Kotlin `jsPluginMediaType`: restore the declared episodic JS type after series was mapped to tv.
pub fn js_plugin_media_type(media_type: &str, supported_types: &[String], season: Option<i32>, episode: Option<i32>) -> String {
    if media_type.eq_ignore_ascii_case("tv") && season.is_some() && episode.is_some()
        && supported_types.iter().any(|t| t.eq_ignore_ascii_case("series"))
    {
        "series".into()
    } else {
        media_type.into()
    }
}

/// Kotlin `pluginContentId(videoId, season, episode)`.
pub fn plugin_content_id(video_id: &str, season: Option<i32>, episode: Option<i32>) -> String {
    let trimmed = video_id.trim();
    if trimmed.is_empty() { return video_id.to_string(); }
    let without_prefix = trimmed.strip_prefix("tmdb:").or_else(|| trimmed.strip_prefix("tmdb/")).unwrap_or(trimmed);
    let without_suffix = match (season, episode) {
        (Some(season), Some(episode)) => {
            without_prefix.strip_suffix(&format!(":{season}:{episode}")).unwrap_or(without_prefix)
        }
        _ => without_prefix,
    };
    let head = without_suffix.split('/').next().unwrap_or("");
    if head.trim().is_empty() { trimmed.to_string() } else { head.to_string() }
}

/// Kotlin `PluginContentIdsTest` and `PluginMediaTypeTest`.
#[cfg(test)]
mod id_and_type_tests {
    use super::*;

    #[test]
    fn playback_ids_lose_their_prefix_and_episode_suffix() {
        assert_eq!(plugin_content_id("tt2575988:5:8", Some(5), Some(8)), "tt2575988");
        assert_eq!(plugin_content_id("tmdb:12345:2:6", Some(2), Some(6)), "12345");
        assert_eq!(plugin_content_id("tt0133093", None, None), "tt0133093");
        assert_eq!(plugin_content_id("tmdb/999/1/2", Some(1), Some(2)), "999");
    }

    #[test]
    fn episodic_tv_uses_the_declared_series_type() {
        let types = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let tv = normalize_plugin_type("series");
        assert_eq!(tv, "tv");
        assert_eq!(js_plugin_media_type(&tv, &types(&["series"]), Some(1), Some(1)), "series");
        assert_eq!(js_plugin_media_type(&tv, &types(&["tv"]), Some(1), Some(1)), "tv");
        assert_eq!(js_plugin_media_type("TV", &types(&["SERIES", "tv"]), Some(0), Some(1)), "series");
        assert_eq!(js_plugin_media_type("tv", &types(&["movie", "tv"]), Some(1), Some(1)), "tv");
        assert_eq!(js_plugin_media_type("tv", &[], Some(1), Some(1)), "tv");
        assert_eq!(js_plugin_media_type("tv", &types(&["series"]), Some(1), None), "tv");
        assert_eq!(js_plugin_media_type("tv", &types(&["series"]), None, Some(1)), "tv");
        for kind in ["movie", "series", "anime", "channel", "custom"] {
            assert_eq!(js_plugin_media_type(kind, &types(&["series", kind]), Some(1), Some(1)), kind);
        }
    }
}
