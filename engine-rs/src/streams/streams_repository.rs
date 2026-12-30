//! Port of StreamsRepository.kt, StreamSearchSessions.kt, StreamFetchSupport.kt.
use std::sync::Arc;
use crate::core::{Core, StateFlow};
use super::plugin_models::PluginScraper;
use super::stream_models::{AddonStreamGroup, StreamItem, StreamsUiState};

#[derive(Clone, Debug, PartialEq)]
pub struct InstalledStreamAddonTarget {
    pub addon_name: String,
    pub addon_id: String,
    pub manifest: crate::content::AddonManifest,
    pub manifest_url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PluginProviderGroup {
    pub addon_id: String,
    pub addon_name: String,
    pub scrapers: Vec<PluginScraper>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StreamSearchTargets {
    pub type_: String,
    pub video_id: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub stream_addons: Vec<InstalledStreamAddonTarget>,
    pub server_sources: Vec<crate::servers::ServerStreamSource>,
    pub plugin_provider_groups: Vec<PluginProviderGroup>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StreamLoadCompletion {
    Addon { group: AddonStreamGroup },
    PluginScraper { addon_id: String, streams: Vec<StreamItem>, error: Option<String> },
}

/// Kotlin `List<PluginScraper>.toPluginProviderGroups(...)`; stage 2 copies the exact parameters.
pub fn to_plugin_provider_groups(_scrapers: &[PluginScraper], _group_by_repository: bool) -> Vec<PluginProviderGroup> { todo!() }
pub fn embedded_stream_group(_addon_name: &str, _addon_id: &str, _streams: Vec<StreamItem>) -> AddonStreamGroup { todo!() }
pub fn present_stream_group(_group: AddonStreamGroup) -> AddonStreamGroup { todo!() }
pub fn with_group_updated(_state: &StreamsUiState, _addon_id: &str, _transform: &dyn Fn(AddonStreamGroup) -> AddonStreamGroup) -> StreamsUiState { todo!() }
pub fn without_pending_groups(_state: &StreamsUiState) -> StreamsUiState { todo!() }
/// Kotlin `MutableStateFlow<StreamsUiState>.prepareDirectDebridStreams(...)`.
pub async fn prepare_direct_debrid_streams(_state: &StateFlow<StreamsUiState>) { todo!() }

/// Kotlin `object PluginResultMerger`; stage 2.
pub struct PluginResultMerger;

/// Kotlin `object StreamSearchSessions`.
pub struct StreamSearchSessions {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl StreamSearchSessions {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    /// Kotlin returns `Flow<StreamLoadCompletion>`; here a channel of completions.
    pub fn search(&self, _profile_id: i32, _targets: StreamSearchTargets, _force_refresh: bool) -> tokio::sync::mpsc::Receiver<StreamLoadCompletion> { todo!() }
    pub async fn clear(&self) { todo!() }
}

/// Kotlin `object StreamsRepository`.
pub struct StreamsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<StreamsUiState>,
}
impl StreamsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(StreamsUiState::default()) } }
    pub fn request_token(_type_: &str, _video_id: &str, _season: Option<i32>, _episode: Option<i32>, _manual_selection: bool) -> String { todo!() }
    #[allow(clippy::too_many_arguments)]
    pub fn reload(&self, _type_: &str, _video_id: &str, _parent_meta_id: Option<&str>, _season: Option<i32>, _episode: Option<i32>, _manual_selection: bool, _content_title: Option<&str>) { todo!() }
    pub fn select_filter(&self, _addon_id: Option<&str>) { todo!() }
    pub fn set_download_filter_mode(&self, _mode: crate::library::DownloadStreamFilterMode) { todo!() }
    pub fn consume_auto_play(&self) { todo!() }
    pub fn is_reused_link(&self, _stream: &StreamItem) -> bool { todo!() }
    pub fn skip_auto_play_stream(&self, _stream: &StreamItem) -> bool { todo!() }
    pub fn cancel_loading(&self) { todo!() }
    pub fn clear(&self) { todo!() }
}
