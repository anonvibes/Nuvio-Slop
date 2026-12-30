//! Port of plugins/PluginRepository.kt (common expect + fullCommonMain actual) and PluginManifestParser.
use std::sync::Arc;
use crate::core::{Core, StateFlow};
use super::plugin_models::*;

pub struct PluginRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<PluginsUiState>,
}

impl PluginRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(PluginsUiState::default()) }
    }
    pub fn initialize(&self) { todo!() }
    pub fn on_profile_changed(&self, _profile_id: i32) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub async fn pull_from_server(&self, _profile_id: i32) -> anyhow::Result<()> { todo!() }
    pub async fn add_repository(&self, _raw_url: &str) -> AddPluginRepositoryResult { todo!() }
    pub fn remove_repository(&self, _manifest_url: &str) { todo!() }
    pub fn refresh_all(&self) { todo!() }
    pub fn refresh_repository(&self, _manifest_url: &str, _push_after_refresh: bool) { todo!() }
    pub fn toggle_scraper(&self, _scraper_id: &str, _enabled: bool) { todo!() }
    pub fn set_plugins_enabled(&self, _enabled: bool) { todo!() }
    pub fn set_group_streams_by_repository(&self, _enabled: bool) { todo!() }
    pub fn set_local_plugin_search_paused(&self, _paused: bool) { todo!() }
    pub fn get_enabled_scrapers_for_type(&self, _type_: &str) -> Vec<PluginScraper> { todo!() }
    pub async fn test_scraper(&self, _scraper_id: &str) -> anyhow::Result<Vec<PluginRuntimeResult>> { todo!() }
    pub async fn execute_scraper(
        &self,
        _scraper: &PluginScraper,
        _tmdb_id: &str,
        _media_type: &str,
        _season: Option<i32>,
        _episode: Option<i32>,
    ) -> anyhow::Result<Vec<PluginRuntimeResult>> { todo!() }
}

/// Kotlin `PluginManifestParser`.
pub fn parse_plugin_manifest(_payload: &str) -> anyhow::Result<PluginManifest> { todo!() }
