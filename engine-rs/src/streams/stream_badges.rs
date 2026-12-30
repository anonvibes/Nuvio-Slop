//! Port of StreamBadgeRules.kt, StreamBadgePresentation.kt, StreamBadgeSettingsRepository.kt (+Storage), BadgeImageLoader.kt.
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use crate::core::{Core, StateFlow};
use super::stream_models::AddonStreamGroup;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct StreamBadgeRules { pub imports: Vec<StreamBadgeImport> }
impl StreamBadgeRules {
    pub fn has_import(&self) -> bool { !self.imports.is_empty() }
    pub fn active_import(&self) -> Option<&StreamBadgeImport> { todo!() }
    pub fn enabled_filter_count(&self) -> usize { todo!() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StreamBadgeImport {
    pub source_url: String,
    pub filters: Vec<StreamBadgeFilter>,
    pub groups: Vec<StreamBadgeGroup>,
    pub is_active: bool,
}

fn default_true() -> bool { true }

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamBadgeFilter {
    #[serde(default)] pub id: String,
    #[serde(default)] pub group_id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub pattern: String,
    #[serde(default, rename = "imageURL")] pub image_url: String,
    #[serde(default = "default_true")] pub is_enabled: bool,
    #[serde(default)] pub tag_color: String,
    #[serde(default)] pub tag_style: String,
    #[serde(default)] pub text_color: String,
    #[serde(default)] pub border_color: String,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamBadgeGroup {
    #[serde(default)] pub id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub color: String,
    #[serde(default = "default_true")] pub is_expanded: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StreamBadgeImportResult {
    Success { rules: StreamBadgeRules },
    Error { message: String },
}

/// Kotlin `object StreamBadgeMatcher`; stage 2 copies its functions.
pub struct StreamBadgeMatcher;

/// Kotlin `object StreamBadgePresentation`.
pub struct StreamBadgePresentation;
impl StreamBadgePresentation {
    pub fn apply(_groups: &[AddonStreamGroup], _rules: &StreamBadgeRules) -> Vec<AddonStreamGroup> { todo!() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StreamBackgroundMode { #[default] Normal, Cinematic }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StreamBadgePlacement { TOP, #[default] BOTTOM }

#[derive(Clone, Debug, PartialEq)]
pub struct StreamBadgeSettingsUiState {
    pub rules: StreamBadgeRules,
    pub show_file_size_badges: bool,
    pub show_addon_logo: bool,
    pub show_in_player: bool,
    pub player_badge_source: String,
    pub badge_placement: StreamBadgePlacement,
    pub background_mode: StreamBackgroundMode,
}
impl Default for StreamBadgeSettingsUiState {
    fn default() -> Self {
        Self { rules: StreamBadgeRules::default(), show_file_size_badges: true, show_addon_logo: false, show_in_player: false,
            player_badge_source: String::new(), badge_placement: StreamBadgePlacement::BOTTOM, background_mode: StreamBackgroundMode::Normal }
    }
}

pub struct StreamBadgeSettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<StreamBadgeSettingsUiState>,
}
impl StreamBadgeSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(StreamBadgeSettingsUiState::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn snapshot(&self) -> StreamBadgeRules { todo!() }
    pub async fn import_stream_badge_rules_from_url(&self, _url: &str) -> StreamBadgeImportResult { todo!() }
    pub fn set_active_stream_badge_rules_source(&self, _source_url: &str) { todo!() }
    pub fn delete_stream_badge_rules_source(&self, _source_url: &str) { todo!() }
    pub fn set_show_file_size_badges(&self, _enabled: bool) { todo!() }
    pub fn set_show_addon_logo(&self, _enabled: bool) { todo!() }
    pub fn set_show_in_player(&self, _enabled: bool) { todo!() }
    pub fn set_player_badge_source(&self, _source: &str) { todo!() }
    pub fn set_badge_placement(&self, _placement: StreamBadgePlacement) { todo!() }
    pub fn set_background_mode(&self, _mode: StreamBackgroundMode) { todo!() }
}
